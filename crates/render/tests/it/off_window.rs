//! A screen build leaves out what is off its window, but nothing that draws in it: also not what
//! an object draws outside the box the document gives it.

use std::sync::Arc;

use cadcraft_doc::{
    Attrib, Block, Common, DashElement, DimKind, DimStyle, Drawing, Entity, EntityKind, HAlign, Handle, Insert, Leader, Line, Linetype, LwPolyline,
    Space, Table, Text, TextStyle, VAlign, entity_bounds,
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

// The synthetic TrueType file: the fonts layer's test-only helper, inlined rather than published
// or depended on.
#[path = "../../../fonts/tests/support/sfnt.rs"]
mod sfnt;

/// A TrueType font whose letters draw ten times their height to the right of where they stand, and "I" as
/// far below it too.
fn far_font() -> &'static str {
    static ONCE: std::sync::Once = std::sync::Once::new();
    square_font("cadcraft-render-far.ttf", 7000, &ONCE)
}

/// A TrueType font, registered once as `name`, with squares for digits and letters that start `lsb`
/// thousandths of an em from where they stand. "I" is far below the line.
fn square_font(name: &'static str, lsb: i16, once: &std::sync::Once) -> &'static str {
    once.call_once(|| {
        let square = |x: i16, y: i16| sfnt::glyph(&[vec![(x, y), (x + 500, y), (x + 500, y + 700), (x, y + 700)]]);
        let bytes = sfnt::bytes(&sfnt::Sfnt {
            glyphs: &[sfnt::notdef(), square(lsb, 0), square(lsb, -7000)],
            cmap: &[
                (0x31, 0x31, 1 - 0x31),
                (0x32, 0x32, 1 - 0x32),
                (0x33, 0x33, 1 - 0x33),
                (0x34, 0x34, 1 - 0x34),
                (0x41, 0x41, 1 - 0x41),
                (0x49, 0x49, 2 - 0x49),
                (0x57, 0x57, 1 - 0x57),
            ],
            advance: 600,
            lsb,
            metrics: 3,
            fs_type: 0,
            ink_box: [lsb, -7000, lsb + 500, 700],
            family: None,
        });
        cadcraft_fonts::ttf::register(name, bytes);
    });
    name
}

/// A generator of its own, so that each run tries the same objects.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }

    fn pick<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())].clone()
    }

    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }

    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.below(10_001) as f64 / 10_000.0
    }

    fn at(&mut self, reach: f64) -> Vec3 {
        Vec3::new(self.between(-reach, reach), self.between(-reach, reach), 0.0)
    }

    fn words(&mut self) -> String {
        let n = self.below(4);
        (0..=n)
            .map(|_| self.pick(&["W", "I", "mmm", "1234", "gjpq", "%%uWord%%u", "%%oO%%o", "\u{6df7}\u{51dd}\u{571f}", "Level +3.50", "@\\", " "]))
            .collect()
    }

    fn text(&mut self) -> Text {
        let style = self.pick(&["Standard", "Outline", "Wide", "Vertical", "Fixed", "Far"]);
        Text {
            insert: self.at(5.0),
            align_pt: if self.chance(4) { None } else { Some(self.at(20.0)) },
            height: self.pick(&[0.0, 0.5, 2.5, 30.0]),
            value: self.words(),
            rotation: self.between(-4.0, 4.0),
            width_factor: self.pick(&[1.0, 0.2, 0.8, 3.0]),
            oblique: self.pick(&[0.0, 0.0, 0.26, -0.5, 1.05, -1.4, 1.5]),
            style: style.into(),
            halign: self.pick(&[HAlign::Left, HAlign::Center, HAlign::Right, HAlign::Aligned, HAlign::Middle, HAlign::Fit]),
            valign: self.pick(&[VAlign::Baseline, VAlign::Bottom, VAlign::Middle, VAlign::Top]),
            backwards: self.chance(4),
            upside_down: self.chance(4),
        }
    }

    fn attribute(&mut self) -> Attrib {
        let text = json!({ "insert": Vec3::ZERO, "height": 1.0, "value": "" });
        let blank: Attrib = from_value(json!({ "tag": "", "text": text })).unwrap();
        Attrib { tag: self.words(), text: self.text(), ..blank }
    }

    fn mtext(&mut self) -> EntityKind {
        let words = self.words();
        let EntityKind::MText(mut t) = mtext(&words.replace('\\', "")) else { unreachable!() };
        t.style = self.pick(&["Standard", "Outline", "Wide", "Vertical", "Fixed", "Far"]).into();
        (t.insert, t.rotation) = (self.at(10.0), self.between(-4.0, 4.0));
        (t.width, t.attach) = (self.pick(&[0.0, 5.0, 60.0]), u8::try_from(self.below(9)).unwrap() + 1);
        EntityKind::MText(t)
    }

    fn dimension(&mut self, block: Option<&str>) -> EntityKind {
        let EntityKind::Dimension(mut dm) = dimension(block) else { unreachable!() };
        dm.kind = match self.below(8) {
            0 => DimKind::Linear { rotation: self.between(-4.0, 4.0) },
            1 => DimKind::Aligned,
            2 => DimKind::Angular,
            3 => DimKind::Angular3P,
            4 => DimKind::Diameter,
            5 => DimKind::Radius,
            6 => DimKind::Ordinate { x_type: self.chance(2), rotation: self.between(-4.0, 4.0) },
            _ => DimKind::ArcLength,
        };
        (dm.defpt, dm.p13, dm.p14, dm.p15, dm.p16) = (self.at(20.0), self.at(20.0), self.at(20.0), self.at(20.0), self.at(20.0));
        (dm.text_mid, dm.user_text_pos, dm.text_rotation) = (self.at(40.0), self.chance(3), self.pick(&[0.0, 0.7]));
        dm.text = self.pick(&["", "<> TYP.", "A long note beside a short dimension", "<>\\Xbelow"]).into();
        if block.is_some() {
            dm.insertion_point = self.at(10.0);
        }
        EntityKind::Dimension(dm)
    }

    fn dim_style(&mut self, s: &mut DimStyle) {
        s.scale = self.pick(&[1.0, 1.0, 5.0]);
        s.arrow_size = self.pick(&[0.0, 0.18, 2.5, 100.0]);
        s.arrow_block = self.pick(&["", "_ArchTick", "_Open30", "_DotSmall", "_None", "_Oblique", "_BoxFilled"]).into();
        s.tick_size = self.pick(&[0.0, 0.0, 0.0, 40.0]);
        (s.ext_offset, s.ext_extend) = (self.pick(&[0.06, 10.0]), self.pick(&[0.18, 1.25, 60.0]));
        s.dim_line_extend = self.pick(&[0.0, 0.0, 50.0]);
        s.center_mark = self.pick(&[0.0, 0.09, -0.09, 25.0, -25.0]);
        s.text_height = self.pick(&[0.18, 2.5, 20.0]);
        (s.text_gap, s.text_fill) = (self.pick(&[0.09, 0.6, -0.6, 30.0, -30.0]), self.pick(&[0, 0, 1]));
        (s.text_above, s.text_just, s.text_move) = (self.pick(&[0, 1, 2, 4]), self.pick(&[0, 1, 2, 3, 4]), self.pick(&[0, 1, 2]));
        (s.text_inside_horizontal, s.text_outside_horizontal) = (self.chance(2), self.chance(2));
        (s.fit, s.text_inside, s.force_line_inside) = (self.pick(&[0, 1, 2, 3, 5]), self.chance(3), self.chance(3));
        s.text_vertical_pos = self.pick(&[0.0, 0.0, 4.0, -4.0]);
        (s.tolerance, s.limits, s.alt) = (self.chance(5), self.chance(5), self.chance(5));
        (s.fixed_ext, s.fixed_ext_length) = (self.chance(4), self.pick(&[1.0, 80.0]));
        s.arc_symbol = self.pick(&[0, 1, 2]);
        s.text_style = self.pick(&["Standard", "Outline", "Wide", "Vertical", "Fixed", "Far"]).into();
    }

    fn insert(&mut self, block: &str) -> Insert {
        let (columns, rows) = if self.chance(3) { (3, 2) } else { (1, 1) };
        from_value(json!({
            "block": block, "insert": self.at(10.0), "scale": Vec3::new(self.pick(&[1.0, -2.0, 0.5]), self.pick(&[1.0, 3.0]), 1.0),
            "rotation": self.between(-4.0, 4.0), "cols": columns, "rows": rows, "colSpacing": 70.0, "rowSpacing": -50.0,
        }))
        .unwrap()
    }
}

/// A letter that draws far from where it stands: in a text, an attribute and the MTEXT of a dimension.
#[test]
fn letters_that_draw_far_from_their_place_stay() {
    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: "Far".into(), font: far_font().into(), ..TextStyle::default() });
    let text = json!({ "insert": Vec3::ZERO, "height": 1.0, "value": "1", "style": "Far" });
    let EntityKind::MText(mut t) = mtext("\\A1;1") else { unreachable!() };
    t.style = "Far".into();
    block(&mut d, "*D1", vec![(Common::default(), EntityKind::MText(t))], 0);
    block(&mut d, "TAG", vec![], 0);
    let mut tagged: Insert = from_value(json!({ "block": "TAG", "insert": Vec3::ZERO })).unwrap();
    tagged.attribs.push(from_value(json!({ "tag": "NO", "text": text })).unwrap());
    let kinds = [EntityKind::Text(from_value(text).unwrap()), EntityKind::Insert(tagged), dimension(Some("*D1"))];
    for kind in &kinds {
        let d = model(&d, &Common::default(), kind);
        let all = build(&d, &Space::Model, &Options::default());
        let at = all.tris.iter().max_by(|p, q| p.x.total_cmp(&q.x)).unwrap();
        assert!(at.x > 9.0, "{at:?}");
        assert_ne!(prims(&d, Some(Bounds2::new(*at, *at).expand(0.1))), 0, "{kind:?}");
    }
}

/// Text placed by the user moves clear of the lines of a straight dimension, as far as its letters reach
/// when they are filled, or by their outlines when they are not.
#[test]
fn placed_text_that_moves_clear_of_the_lines_stays() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let font = square_font("cadcraft-render-squares.ttf", 0, &ONCE);
    for fill in [0, 1] {
        let mut d = Drawing::new_metric();
        d.header.set_i64("TEXTFILL", fill);
        d.text_styles.push(TextStyle { name: "Squares".into(), font: font.into(), ..TextStyle::default() });
        let s = &mut d.dim_styles[0];
        (s.text_style, s.scale, s.arrow_size, s.text_height, s.text_above, s.text_just) = ("Squares".into(), 5.0, 0.0, 20.0, 1, 1);
        let EntityKind::Dimension(mut dm) = dimension(None) else { return };
        dm.kind = DimKind::Linear { rotation: 1.216 };
        (dm.defpt, dm.p13, dm.p14) = (Vec3::new(2.0, 11.0, 0.0), Vec3::new(15.6, -8.2, 0.0), Vec3::new(10.1, -7.0, 0.0));
        (dm.text_mid, dm.text, dm.user_text_pos) = (Vec3::new(-2.0, -38.6, 0.0), "<> TYP.".into(), true);
        let d = model(&d, &Common::default(), &EntityKind::Dimension(dm));
        let all = build(&d, &Space::Model, &Options::default());
        let at = all.verts.iter().chain(&all.tris).min_by(|p, q| p.x.total_cmp(&q.x)).unwrap();
        assert_ne!(prims(&d, Some(Bounds2::new(*at, *at).expand(0.1))), 0, "TEXTFILL {fill}: {at:?}");
    }
}

/// Whatever an object of any kind with text or sizes of its own draws, a window there has it: at
/// the ends of what is drawn to each side, on its own and in a large block.
#[test]
fn what_any_text_dimension_or_reference_draws_in_a_window_stays() {
    let mut r = Random(11);
    let mut missing = std::collections::BTreeMap::<&str, (usize, String)>::new();
    for _ in 0..1500 {
        let mut d = Drawing::new_metric();
        d.header.set_f64("TEXTSIZE", 2.5);
        for (name, font, height, oblique, vertical) in [
            ("Outline", "Arial", 0.0, 0.0, false),
            ("Wide", "DejaVu Sans", 0.0, 0.9, false),
            ("Vertical", "txt.shx", 0.0, 0.0, true),
            ("Fixed", "", 12.0, -1.2, false),
            ("Far", far_font(), 0.0, 0.0, false),
        ] {
            d.text_styles.push(TextStyle { name: name.into(), font: font.into(), height, oblique, vertical, ..TextStyle::default() });
        }
        let mut style = d.dim_styles[0].clone();
        r.dim_style(&mut style);
        d.dim_styles[0] = style;
        let parts = vec![(Common::default(), r.mtext()), (Common::default(), EntityKind::Text(r.text())), (Common::default(), r.dimension(None))];
        block(&mut d, "PARTS", parts, 0);
        // Without the MTEXT, which a reference is always drawn for.
        let parts = vec![(Common::default(), EntityKind::Text(r.text())), (Common::default(), r.dimension(Some("PARTS")))];
        block(&mut d, "PART", parts, 0);
        let (what, kind) = match r.below(8) {
            0 => ("text", EntityKind::Text(r.text())),
            1 => ("attribute definition", EntityKind::AttDef(r.attribute())),
            2 | 3 => ("dimension", r.dimension(None)),
            4 => ("dimension with a block", r.dimension(Some("PARTS"))),
            5 => ("reference", EntityKind::Insert(r.insert("PART"))),
            6 => {
                let mut ins = r.insert("PART");
                ins.attribs = (0..2).map(|_| r.attribute()).collect();
                ("reference with attributes", EntityKind::Insert(ins))
            }
            _ => {
                let vertices: Vec<Vec3> = (0..3).map(|_| r.at(10.0)).collect();
                ("leader", EntityKind::Leader(from_value(json!({ "vertices": vertices })).unwrap()))
            }
        };
        let alone = model(&d, &Common::default(), &kind);
        block(&mut d, "LARGE", vec![(Common::default(), kind.clone())], 200);
        let within = model(&d, &Common::default(), &reference("LARGE"));
        let all = build(&alone, &Space::Model, &Options::default());
        let size = (all.bounds.max - all.bounds.min).len();
        let ends: [fn(&Vec2) -> f64; 4] = [|p| p.x, |p| -p.x, |p| p.y, |p| -p.y];
        let points: Vec<&Vec2> = all.verts.iter().chain(&all.tris).collect();
        // The ends, and some of the points between: parts of the object that do not reach as far.
        let outer = ends.iter().filter_map(|end| points.iter().copied().max_by(|p, q| end(p).total_cmp(&end(q))));
        let others: Vec<&Vec2> = (0..if points.is_empty() { 0 } else { 4 }).map(|_| points[r.below(points.len())]).collect();
        for at in outer.chain(others) {
            let window = Bounds2::new(*at, *at).expand(size * 1e-4);
            for (d, place) in [(&alone, "alone"), (&within, "in a block")] {
                if place == "in a block" && what == "attribute definition" {
                    continue;
                }
                // That very point, not only something else the object draws.
                let shown = build(d, &Space::Model, &Options { view: Some(window), on_screen: true, ..Options::default() });
                if !shown.verts.iter().chain(&shown.tris).any(|p| p.dist(*at) <= size * 1e-6) {
                    let m = missing.entry(what).or_insert_with(|| (0, format!("{place} at {at:?}: {kind:?}")));
                    m.0 += 1;
                }
            }
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}
