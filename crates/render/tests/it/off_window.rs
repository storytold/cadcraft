//! A screen build leaves out what is off its window, but nothing that draws in it: also not what
//! an object draws outside the box the document gives it.

use std::sync::Arc;

use cadcraft_doc::{
    Block, Common, DashElement, Drawing, Entity, EntityKind, Handle, Insert, Leader, Line, Linetype, LwPolyline, Space, Table, entity_bounds,
};
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use cadcraft_render::{Options, build};
use serde_json::{from_value, json};

fn line(a: Vec2, b: Vec2) -> EntityKind {
    EntityKind::Line(Line { a: Vec3::new(a.x, a.y, 0.0), b: Vec3::new(b.x, b.y, 0.0) })
}

fn reference(block: &str) -> EntityKind {
    EntityKind::Insert(Insert { block: block.into(), ..Insert::default() })
}

/// A leader far shorter than its arrowhead ([`large_arrows`]).
fn short_leader() -> EntityKind {
    EntityKind::Leader(from_value::<Leader>(json!({ "vertices": [Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0)] })).unwrap())
}

fn mtext(contents: &str) -> EntityKind {
    let text = json!({ "insert": Vec3::ZERO, "height": 2.5, "width": 0.0, "attach": 1, "rotation": 0.0, "style": "Standard", "contents": contents });
    EntityKind::MText(from_value(text).unwrap())
}

/// A dimension of 10 units, drawn from `block` if it has one.
fn dimension(block: Option<&str>) -> EntityKind {
    let points = json!({
        "kind": "aligned", "defpt": Vec3::new(10.0, 5.0, 0.0), "textMid": Vec3::new(5.0, 5.0, 0.0), "p13": Vec3::ZERO, "p14": Vec3::new(10.0, 0.0, 0.0),
        "p15": Vec3::ZERO, "p16": Vec3::ZERO, "text": "", "style": "Standard", "measurement": 10.0, "textRotation": 0.0, "userTextPos": false, "block": block,
    });
    EntityKind::Dimension(from_value(points).unwrap())
}

fn large_arrows(d: &mut Drawing) {
    d.dim_styles.iter_mut().for_each(|s| (s.arrow_size, s.scale) = (100.0, 1.0));
}

/// Adds block `name` of `parts` and `far` lines a long way below them.
fn block(d: &mut Drawing, name: &str, parts: Vec<(Common, EntityKind)>, far: usize) {
    let mut b = Block::new(name);
    let lines = (0..far).map(|i| (Common::default(), line(Vec2::new(i as f64 * 10.0, -1e7), Vec2::new(i as f64 * 10.0 + 1.0, -1e7))));
    for (i, (common, kind)) in (1u64..).zip(parts.into_iter().chain(lines)) {
        b.entities.push(Entity { common, ..Entity::new(Handle(0x10_0000 + i), kind) });
    }
    d.blocks.insert(name.into(), Arc::new(b));
}

fn model(d: &Drawing, common: &Common, kind: &EntityKind) -> Drawing {
    let mut d = d.clone();
    d.add(&Space::Model, common.clone(), kind.clone()).unwrap();
    d
}

fn prims(d: &Drawing, view: Option<Bounds2>) -> usize {
    build(d, &Space::Model, &Options { view, on_screen: true, ..Options::default() }).prims.len()
}

/// `kind` reaches past its box, and draws in a window there: on its own, in a block of its own, in
/// a large block, and in a block nested in a large one.
#[track_caller]
fn stays(what: &str, d: &Drawing, common: &Common, kind: &EntityKind) {
    let alone = model(d, common, kind);
    let e = alone.model.iter().next().unwrap();
    let (kept, all) = (entity_bounds(&alone, e, 0), build(&alone, &Space::Model, &Options::default()));
    let kept = kept.expand(kept.width().max(kept.height()) * 0.1);
    let past = |p: &&Vec2| (p.x - kept.max.x).max(kept.min.x - p.x).max(p.y - kept.max.y).max(kept.min.y - p.y);
    let at = all.verts.iter().chain(&all.tris).max_by(|p, q| past(p).total_cmp(&past(q))).unwrap();
    assert!(past(&at) > 0.0, "{what}: draws past its box {kept:?} at {at:?}");
    let window = Some(Bounds2::new(*at, *at).expand(past(&at) * 0.5));
    let whole = prims(&alone, None);
    assert_eq!(prims(&alone, window), whole, "{what}, at top level");
    let mut d = d.clone();
    let part = || vec![(common.clone(), kind.clone())];
    block(&mut d, "OWN", part(), 0);
    block(&mut d, "LARGE", part(), 200);
    block(&mut d, "NESTING", vec![(Common::default(), reference("OWN"))], 200);
    for name in ["OWN", "LARGE", "NESTING"] {
        assert_eq!(prims(&model(&d, &Common::default(), &reference(name)), window), whole, "{what}, in {name}");
    }
}

#[test]
fn a_leaders_arrowhead_and_a_wide_polylines_corner_stay() {
    let mut d = Drawing::new_metric();
    large_arrows(&mut d);
    stays("leader", &d, &Common::default(), &short_leader());
    let corners = [(-1.0, 1.0), (0.0, 0.0), (-1.0, -1.0)].map(|(x, y)| json!({ "p": Vec2::new(x, y), "bulge": 0.0 }));
    let wide = from_value::<LwPolyline>(json!({ "vertices": corners, "closed": false, "const_width": 2.0, "elevation": 0.0 })).unwrap();
    stays("wide polyline", &d, &Common::default(), &EntityKind::LwPolyline(wide));
}

#[test]
fn text_below_the_frame_of_a_table_stays() {
    let table = json!({
        "insert": Vec3::ZERO, "colWidths": [30.0], "rowHeights": [5.0], "textHeight": 2.5,
        "cells": [[{ "text": "word ".repeat(40) }]],
    });
    stays("table", &Drawing::new_metric(), &Common::default(), &EntityKind::Table(from_value::<Table>(table).unwrap()));
}

/// A dimension whose own block draws past the box of its parts. Without the block, its background
/// reaches past its text by the gap of its style.
#[test]
fn what_a_dimension_draws_past_its_box_stays() {
    let mut d = Drawing::new_metric();
    let mut leaders = d.clone();
    large_arrows(&mut leaders);
    block(&mut leaders, "*D1", vec![(Common::default(), short_leader())], 0);
    stays("dimension with a block", &leaders, &Common::default(), &dimension(Some("*D1")));
    // The space after a paragraph (`\pse`) is not in the box of a text.
    block(&mut d, "*D2", vec![(Common::default(), mtext("\\pse8;1234\\P1234\\P1234\\P1234"))], 0);
    stays("dimension with spaced paragraphs", &d, &Common::default(), &dimension(Some("*D2")));
    d.dim_styles.iter_mut().for_each(|s| (s.text_gap, s.text_fill) = (200.0, 1));
    stays("background of a dimension", &d, &Common::default(), &dimension(None));
}

/// The background of a text at 45 degrees reaches the diagonal of its gap along each axis.
#[test]
fn the_background_of_a_turned_text_of_a_dimension_stays() {
    let mut d = Drawing::new_metric();
    d.dim_styles.iter_mut().for_each(|s| (s.text_gap, s.text_fill) = (1000.0, 1));
    let EntityKind::MText(mut t) = mtext("10") else { return };
    t.rotation = std::f64::consts::FRAC_PI_4;
    block(&mut d, "*D1", vec![(Common::default(), EntityKind::MText(t))], 0);
    let d = model(&d, &Common::default(), &dimension(Some("*D1")));
    let all = build(&d, &Space::Model, &Options::default());
    let corner = |along: fn(&Vec2) -> f64| *all.verts.iter().chain(&all.tris).max_by(|p, q| along(p).total_cmp(&along(q))).unwrap();
    for at in [corner(|p| p.x), corner(|p| -p.x), corner(|p| p.y), corner(|p| -p.y)] {
        assert!(at.x.abs().max(at.y.abs()) > 1400.0, "{at:?}");
        assert_eq!(prims(&d, Some(Bounds2::new(at, at).expand(1.0))), prims(&d, None), "{at:?}");
    }
}

/// Blocks of dimensions of blocks of dimensions, eight at each of 14 levels: each is measured once,
/// not once for each of the 8^14 ways that lead to the last.
#[test]
fn nested_blocks_of_dimensions_are_measured_once() {
    let mut d = Drawing::new_metric();
    block(&mut d, "*D14", vec![(Common::default(), line(Vec2::ZERO, Vec2::new(1.0, 1.0)))], 0);
    for i in (0..14).rev() {
        let next = format!("*D{}", i + 1);
        block(&mut d, &format!("*D{i}"), vec![(Common::default(), dimension(Some(&next))); 8], 0);
    }
    let d = model(&d, &Common::default(), &dimension(Some("*D0")));
    let window = Some(Bounds2::new(Vec2::new(1000.0, 1000.0), Vec2::new(1100.0, 1100.0)));
    assert_eq!(prims(&d, window), 0);
}

/// The text of a linetype is beside the line, whether the line has the linetype itself, from its
/// layer or from the reference it is in.
#[test]
fn the_text_of_a_linetype_stays() {
    let mut d = Drawing::new_metric();
    let text = DashElement { text: Some("GAS".into()), style: Some("Standard".into()), scale: 5.0, ..DashElement::dash(-12.0) };
    d.linetypes.push(Linetype {
        name: "GAS".into(),
        description: String::new(),
        pattern: vec![DashElement::dash(5.0), text, DashElement::dash(-2.0)],
    });
    let mut pipes = d.layer("0").unwrap().clone();
    (pipes.name, pipes.linetype) = ("PIPES".into(), "gas".into());
    d.layers.push(pipes);
    let own = Common { linetype: "GAS".into(), ..Common::default() };
    let by_layer = Common { layer: "PIPES".into(), ..Common::default() };
    let pipe = line(Vec2::ZERO, Vec2::new(20.0, 0.0));
    stays("own linetype", &d, &own, &pipe);
    stays("linetype of the layer", &d, &by_layer, &pipe);
    // From the reference: ByBlock its own, and on layer 0 that of its layer. Also one level down.
    let window = Some(Bounds2::new(Vec2::new(4.0, 3.0), Vec2::new(16.0, 13.0)));
    for (what, inside, outside) in
        [("ByBlock", Common { linetype: "ByBlock".into(), ..Common::default() }, own), ("layer 0", Common::default(), by_layer)]
    {
        let whole = prims(&model(&d, &outside, &pipe), None);
        block(&mut d, "PIPE", vec![(inside.clone(), pipe.clone())], 200);
        block(&mut d, "OUTER", vec![(inside, reference("PIPE"))], 200);
        for name in ["PIPE", "OUTER"] {
            let shown = |view| {
                let l = build(&model(&d, &outside, &reference(name)), &Space::Model, &Options { view, on_screen: true, ..Options::default() });
                l.verts.iter().chain(&l.tris).filter(|p| p.y > -1e6).count()
            };
            assert!(whole > 1 && shown(None) > 4);
            assert_eq!(shown(window), shown(None), "{what} from the reference to {name}");
        }
    }
}

/// ATTMODE 2 (ATTDISP On) shows an attribute that is hidden by itself, which has no box.
#[test]
fn a_hidden_attribute_shown_by_attmode_stays() {
    let mut d = Drawing::new_metric();
    block(&mut d, "TAG", vec![(Common::default(), line(Vec2::new(0.0, 1e4), Vec2::new(1.0, 1e4)))], 0);
    let text = json!({ "insert": Vec3::ZERO, "height": 2.5, "value": "HIDDEN" });
    let attrib = from_value(json!({ "tag": "T", "text": text, "invisible": true })).unwrap();
    let kind = EntityKind::Insert(Insert { block: "TAG".into(), attribs: vec![attrib], ..Insert::default() });
    d.header.set_i64("ATTMODE", 2);
    stays("attribute", &d, &Common::default(), &kind);
    d.header.set_i64("ATTMODE", 1);
    let window = Some(Bounds2::new(Vec2::ZERO, Vec2::new(5.0, 2.0)));
    assert_eq!(prims(&model(&d, &Common::default(), &kind), window), 0, "not shown, the reference is off the window");
}

/// Two blocks that lead back to each other: what is known of one while the other is being worked
/// out is not kept as the answer.
#[test]
fn a_line_without_end_in_a_loop_of_blocks_stays() {
    let mut d = Drawing::new_metric();
    let endless: EntityKind = EntityKind::XLine(from_value(json!({ "base": Vec3::ZERO, "dir": Vec3::new(1.0, 0.0, 0.0) })).unwrap());
    let short = line(Vec2::ZERO, Vec2::new(1.0, 1.0));
    block(&mut d, "A", vec![(Common::default(), reference("B")), (Common::default(), endless)], 0);
    block(&mut d, "B", vec![(Common::default(), reference("A")), (Common::default(), short)], 0);
    let mut both = model(&d, &Common::default(), &reference("A"));
    both.add(&Space::Model, Common::default(), reference("B")).unwrap();
    let window = Some(Bounds2::new(Vec2::new(500.0, -1.0), Vec2::new(510.0, 1.0)));
    assert_eq!(prims(&both, window), prims(&both, None));
}

/// At 1e15 the window mapped into a block is off by more than a short line's length.
#[test]
fn a_short_line_far_from_the_origin_of_its_block_stays() {
    let mut d = Drawing::new_metric();
    let x = 1e15;
    block(&mut d, "FAR", vec![(Common::default(), line(Vec2::new(x, 0.0), Vec2::new(x + 0.25, 0.0)))], 200);
    let turned = |rotation: f64| EntityKind::Insert(Insert { block: "FAR".into(), rotation, ..Insert::default() });
    for i in 0..50 {
        let d = model(&d, &Common::default(), &turned(0.1 + f64::from(i) * 0.02));
        let l = build(&d, &Space::Model, &Options { on_screen: true, ..Options::default() });
        let e = l.prims.iter().map(|p| l.points(p)).find(|p| p.iter().all(|q| q.y.abs() > 1e8 || q.x.abs() > 1e14)).unwrap();
        let window = Some(Bounds2::new(e[0], e[0]).expand(0.01));
        assert_eq!(prims(&d, window), 1, "turned by {}", 0.1 + f64::from(i) * 0.02);
    }
}

/// What is known to draw inside its box is still left out.
#[test]
fn a_leader_and_a_reference_off_the_window_are_left_out() {
    let mut d = Drawing::new_metric();
    block(&mut d, "PART", vec![(Common::default(), line(Vec2::ZERO, Vec2::new(10.0, 5.0)))], 0);
    let leader = json!({ "vertices": [Vec3::ZERO, Vec3::new(10.0, 10.0, 0.0)] });
    let window = Some(Bounds2::new(Vec2::new(1000.0, 1000.0), Vec2::new(1100.0, 1100.0)));
    for kind in [EntityKind::Leader(from_value::<Leader>(leader).unwrap()), reference("PART")] {
        let d = model(&d, &Common::default(), &kind);
        assert!(prims(&d, None) > 0);
        assert_eq!(prims(&d, window), 0, "{kind:?}");
    }
}

/// What lets the MTEXT in a dimension's block be left out by its box: the box holds what is drawn
/// of any text without paragraph formatting, whatever else is in it.
#[test]
fn the_box_of_an_mtext_without_paragraph_formatting_holds_it() {
    let words = "word |W|MMMM |^I|\u{6df7}\u{51dd}\u{571f} |a-long-word-that-does-not-fit |{\\fArial|b1;Bold} ".replace("Arial|b1", "Arial/b1");
    let codes = "|\\P|\\H2x;|\\H12;|\\W3;|\\T3;|\\S1/2; |\\S+0.1^-0.2; |\\A1;|\\L|\\O|\\Q30;";
    let all = words + codes;
    let parts: Vec<String> = all.split('|').map(|p| p.replace("Arial/b1", "Arial|b1")).collect();
    let mut seed = 7u64;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % n
    };
    for _ in 0..2000 {
        let contents: String = (0..=next(20)).map(|_| parts[next(parts.len())].as_str()).collect();
        let EntityKind::MText(mut t) = mtext(&contents) else { return };
        (t.width, t.attach) = ([0.0, 5.0, 20.0, 60.0][next(4)], u8::try_from(next(9)).unwrap() + 1);
        let d = model(&Drawing::new_metric(), &Common::default(), &EntityKind::MText(t));
        let (kept, drawn) = (entity_bounds(&d, d.model.iter().next().unwrap(), 0), build(&d, &Space::Model, &Options::default()).bounds);
        let kept = kept.expand(kept.width().max(kept.height()) * 0.1);
        assert!(drawn.is_empty() || kept.contains_box(&drawn), "{contents:?}: {kept:?} holds {drawn:?}");
    }
}
