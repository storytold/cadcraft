//! Picking (and the hover highlight, which picks the same way) finds dimensions and multileaders
//! anywhere on their words, as plain text is found anywhere inside its box.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, Space};
use cadcraft_engine::geom::{Bounds2, PolyVertex, Vec2};
use cadcraft_engine::render;
use cadcraft_engine::select::pick;
use serde_json::json;

/// The last entity of `kind` and the box (centre, half size along the text, angle) of its words, as
/// drawn at the current annotation scale.
fn text_of(s: &Session, kind: &str) -> (Handle, Vec2, Vec2, f64) {
    let d = s.doc().unwrap();
    let e = d.model.iter().filter(|e| format!("{:?}", e.kind).starts_with(kind)).last().unwrap();
    let (pts, angle): (Vec<Vec2>, f64) = match &d.anno_shown(e) {
        EntityKind::Dimension(dm) => {
            let g = render::dimension_in(d, dm);
            (g.text.iter().flatten().chain(g.text_glyphs.iter().flatten().flatten()).copied().collect(), g.text_angle)
        }
        EntityKind::MLeader(m) => {
            let t = m.text.as_ref().unwrap();
            (render::layout_mtext_entity(d, t).strokes.into_iter().flatten().collect(), t.rotation)
        }
        _ => unreachable!(),
    };
    let b = Bounds2::from_points(pts.iter().map(|q| q.rotate(-angle)));
    (e.handle, b.center().rotate(angle), Vec2::new(b.width() / 2.0, b.height() / 2.0), angle)
}

/// A point `(u, v)` half-sizes from the text box's centre, along and across the text.
fn at(c: Vec2, half: Vec2, angle: f64, u: f64, v: f64) -> Vec2 {
    c + Vec2::new(half.x * u, half.y * v).rotate(angle)
}

#[test]
fn dimension_and_multileader_text_is_picked_anywhere_on_its_words() {
    let mut s = Session::new();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30], "text": "TWO WORDS HERE"})).unwrap();
    let (h, c, half, angle) = text_of(&s, "Dimension");
    let tiny = half.y * 0.01;
    let d = s.doc().unwrap();
    // Between letters, at the ends and the corners of the words: all the dimension.
    for (u, v) in [(0.0, 0.0), (0.33, 0.1), (-0.9, -0.8), (0.9, 0.8), (0.5, -0.5)] {
        assert_eq!(pick(d, &Space::Model, at(c, half, angle, u, v), tiny), Some(h), "({u}, {v})");
    }
    assert_eq!(pick(d, &Space::Model, at(c, half, angle, 0.0, 6.0), tiny), None, "well above the words: nothing");

    s.execute("mleader", &json!({"points": [[200, 0], [220, 20]], "text": "LEADER NOTE"})).unwrap();
    let (h, c, half, angle) = text_of(&s, "MLeader");
    let d = s.doc().unwrap();
    for (u, v) in [(0.0, 0.0), (0.4, 0.2), (-0.8, -0.6)] {
        assert_eq!(pick(d, &Space::Model, at(c, half, angle, u, v), half.y * 0.01), Some(h), "leader text ({u}, {v})");
    }
}

/// An annotative dimension or multileader is picked on its words at the size the annotation scale
/// draws them, not at their paper size. A dimension's stored block, which is not drawn then, does
/// not matter.
#[test]
fn annotative_text_is_picked_at_the_size_it_draws() {
    let mut s = Session::new();
    s.execute("dimstyle", &json!({"name": "Anno", "annotative": true, "current": true})).unwrap();
    s.execute("mleaderstyle", &json!({"name": "Anno", "annotative": true, "current": true})).unwrap();
    s.execute("setvar", &json!({"name": "CANNOSCALE", "value": "1:50"})).unwrap();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [5000, 0], "at": [2500, 1500], "text": "TWO WORDS HERE"})).unwrap();
    s.execute("mleader", &json!({"points": [[10000, 0], [11000, 1000]], "text": "LEADER NOTE"})).unwrap();
    let words = |s: &Session, kind: &str, what: &str| {
        let (h, c, half, angle) = text_of(s, kind);
        let d = s.doc().unwrap();
        for (u, v) in [(0.0, 0.0), (0.33, 0.1), (-0.9, -0.8), (0.9, 0.8)] {
            assert_eq!(pick(d, &Space::Model, at(c, half, angle, u, v), half.y * 0.01), Some(h), "{what} ({u}, {v})");
        }
        assert_eq!(pick(d, &Space::Model, at(c, half, angle, 0.0, 3.0), half.y * 0.01), None, "{what}: above the words");
        h
    };
    words(&s, "MLeader", "multileader");
    let h = words(&s, "Dimension", "dimension");
    let d = s.doc_mut().unwrap();
    d.blocks.insert("*D1".into(), std::sync::Arc::new(cadcraft_engine::doc::Block::new("*D1")));
    d.modify_entity(h, |e| {
        let EntityKind::Dimension(dm) = &mut e.kind else { panic!() };
        dm.block = Some("*D1".into());
    })
    .unwrap();
    words(&s, "Dimension", "dimension with a block");
}

#[test]
fn slanted_dimension_text_is_picked_inside_its_turned_box_only() {
    let mut s = Session::new();
    // Text along the dimension line (not kept horizontal), as in most surveying styles.
    for name in ["DIMTIH", "DIMTOH"] {
        s.execute("setvar", &json!({"name": name, "value": 0})).unwrap();
    }
    s.execute("dimaligned", &json!({"p1": [0, 0], "p2": [100, 100], "at": [40, 60], "text": "SLANTED LABEL"})).unwrap();
    let (h, c, half, angle) = text_of(&s, "Dimension");
    assert!((angle - std::f64::consts::FRAC_PI_4).abs() < 1e-6, "aligned with the 45° line: {angle}");
    let d = s.doc().unwrap();
    let tiny = half.y * 0.01;
    assert_eq!(pick(d, &Space::Model, at(c, half, angle, 0.6, 0.0), tiny), Some(h));
    // Inside the axis-aligned box around the turned words, but off them (and off the lines).
    let off = at(c, half, angle, 0.3, 4.0);
    let aabb = Bounds2::from_points([
        at(c, half, angle, -1.0, -1.0),
        at(c, half, angle, 1.0, -1.0),
        at(c, half, angle, 1.0, 1.0),
        at(c, half, angle, -1.0, 1.0),
    ]);
    assert!(aabb.contains(off), "the probe sits in the loose box");
    assert_ne!(pick(d, &Space::Model, off, tiny), Some(h), "but not on the words");
}

#[test]
fn a_dimension_drawn_from_its_block_is_picked_on_the_block_text() {
    // As AutoCAD saves dimensions: the geometry in an anonymous block, here with the text moved
    // well away from where the dimension's own geometry would set it.
    let mut s = Session::new();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30]})).unwrap();
    s.execute("mtext", &json!({"at": [400, 400], "text": "MOVED TEXT", "height": 5})).unwrap();
    let d = s.doc_mut().unwrap();
    let text = d.model.iter().find(|e| matches!(e.kind, EntityKind::MText(_))).unwrap().as_ref().clone();
    let dim = d.model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    d.model.remove(text.handle);
    let mut entities = cadcraft_engine::doc::EntityStore::new();
    entities.push(text);
    let block = cadcraft_engine::doc::Block {
        xref_overlay: false,
        xref_status: Default::default(),
        name: "*D1".into(),
        annotative: false,
        base: Default::default(),
        entities,
        description: String::new(),
        anonymous: true,
        xref_path: None,
        explodable: true,
        units: 0,
        scale_uniformly: false,
        array: None,
        xref_stamp: None,
    };
    d.blocks.insert("*D1".into(), std::sync::Arc::new(block));
    d.model.modify(dim, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = Some("*D1".into());
        }
    });
    let d = s.doc().unwrap();
    let m = render::layout_mtext_entity(
        d,
        match &d.block("*D1").unwrap().entities.iter().next().unwrap().kind {
            EntityKind::MText(t) => t,
            _ => unreachable!(),
        },
    );
    let mid = m.bounds.center();
    assert_eq!(pick(d, &Space::Model, mid, 0.01), Some(dim), "on the block's text");
    assert_eq!(pick(d, &Space::Model, Vec2::new(50.0, 33.0), 0.01), None, "not where the dimension would have set it");
}

/// Dimensions and block references are picked on what they draw (and their text inside its box),
/// not along the edges of their bounding box, which run through empty space: a dimension's box
/// reaches out to its definition points, so its bottom edge lay on the line between them.
#[test]
fn bounding_box_edges_pick_nothing() {
    use cadcraft_engine::doc::entity_bounds;
    let mut s = Session::new();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30], "text": "16.00"})).unwrap();
    let d = s.doc().unwrap();
    let dim = d.model.iter().last().unwrap();
    let b = entity_bounds(d, dim, 0);
    let (h, mid_x) = (dim.handle, (b.min.x + b.max.x) / 2.0);
    let d = s.doc().unwrap();
    assert_eq!(pick(d, &Space::Model, Vec2::new(mid_x, b.min.y), 0.01), None, "bottom edge, between the definition points");
    assert_eq!(pick(d, &Space::Model, Vec2::new(mid_x, 30.0), 0.01), Some(h), "the dimension line still is");

    // A block of a diagonal line, a text and an attribute definition, each value a word with a
    // wide gap between its letters, and a reference with an attribute. The block's text was
    // already picked on its strokes, never inside its box; a block reference never had its box
    // edges as pick lines.
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let t = s.execute("text", &json!({"at": [20, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    let a = s.execute("attdef", &json!({"tag": "ID", "prompt": "Id", "default": "I      I", "at": [20, 5], "height": 2})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Mark", "base": [0, 0], "handles": [l, t, a]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Mark", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Insert(ins) = &d.entity(h).unwrap().kind else { unreachable!() };
    let attribute = turned_box(d, &ins.attribs[0].text).0;
    let block_text = turned_box(d, &text_def(d, "Mark")).0 + Vec2::new(100.0, 100.0);
    // In the gap between the letters, inside the boxes: the reference.
    assert_eq!(pick(d, &Space::Model, block_text, 0.01), Some(h), "between the letters of the block's text");
    assert_eq!(pick(d, &Space::Model, attribute, 0.01), Some(h), "between the letters of the attribute");
    // On the line: the reference; on the box's bottom edge, away from the line: nothing.
    assert_eq!(pick(d, &Space::Model, Vec2::new(105.0, 105.0), 0.01), Some(h));
    let b = entity_bounds(d, d.entity(h).unwrap(), 0);
    assert_eq!(pick(d, &Space::Model, Vec2::new(108.0, b.min.y), 0.01), None);
}

/// The first TEXT of block `name`.
fn text_def(d: &cadcraft_engine::doc::Drawing, name: &str) -> cadcraft_engine::doc::Text {
    d.block(name).unwrap().entities.iter().find_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.clone()) } else { None }).unwrap()
}

/// The centre of the box around what `t` draws, turned with it, and that box's upright corners
/// (the box around the turned text, whose corners hold nothing drawn when it is turned).
fn turned_box(d: &cadcraft_engine::doc::Drawing, t: &cadcraft_engine::doc::Text) -> (Vec2, [Vec2; 4]) {
    let (shaped, _) = render::place_text_entity(d, t, &t.value);
    let pts: Vec<Vec2> = shaped.strokes.into_iter().flatten().chain(shaped.glyphs.into_iter().flatten().flatten()).collect();
    let b = Bounds2::from_points(pts.iter().map(|q| q.rotate(-t.rotation)));
    (b.center().rotate(t.rotation), Bounds2::from_points(pts.iter().copied()).corners())
}

/// A fence, a crossing window and a crossing polygon across a block reference's text select it,
/// away from the lines its block also draws; the edges of its bounding box still select nothing.
#[test]
fn a_fence_or_crossing_across_block_text_selects_the_reference() {
    use cadcraft_engine::select::{select_fence, select_polygon, select_window};
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let t = s.execute("text", &json!({"at": [20, 0], "height": 2, "text": "TAG"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Mark", "base": [0, 0], "handles": [l, t]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Mark", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    // Down through the text (x 120 to about 125, y 100 to 102), well right of the line.
    let fence = [Vec2::new(121.5, 110.0), Vec2::new(121.5, 95.0)];
    assert_eq!(select_fence(d, &Space::Model, &fence), [h]);
    let bx = Bounds2::new(Vec2::new(121.0, 100.5), Vec2::new(122.0, 101.5));
    assert_eq!(select_window(d, &Space::Model, bx, true), [h], "a crossing box inside the text");
    let poly = [Vec2::new(121.0, 95.0), Vec2::new(122.0, 95.0), Vec2::new(122.0, 101.0), Vec2::new(121.0, 101.0)];
    assert_eq!(select_polygon(d, &Space::Model, &poly, true), [h], "a crossing polygon over the text's edge");
    // A fence along the empty middle of the reference, crossing neither the line nor the text.
    assert!(select_fence(d, &Space::Model, &[Vec2::new(112.0, 108.0), Vec2::new(118.0, 108.0)]).is_empty());
}

/// A crossing box or polygon wholly inside a block reference's text, or inside a SOLID its block
/// fills, selects the reference, as it would select the text or the SOLID; one in the reference's
/// empty space, which its bounding box also covers, selects nothing.
#[test]
fn a_crossing_inside_block_text_or_fill_selects_the_reference_and_empty_space_does_not() {
    use cadcraft_engine::doc::{Common, Solid};
    use cadcraft_engine::geom::Vec3;
    use cadcraft_engine::select::{select_polygon, select_window};
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let t = s.execute("text", &json!({"at": [20, 0], "height": 2, "text": "TAG"})).unwrap()["handle"].clone();
    // A filled triangle at x 30 to 40.
    let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let solid = s
        .doc_mut()
        .unwrap()
        .add(&Space::Model, Common::default(), EntityKind::Solid(Solid { corners: [v(30.0, 0.0), v(40.0, 0.0), v(30.0, 10.0), v(30.0, 10.0)] }))
        .unwrap();
    s.execute("block", &json!({"name": "Mark", "base": [0, 0], "handles": [l, t, solid.hex()]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Mark", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let crossing = |x0: f64, y0: f64, x1: f64, y1: f64| select_window(d, &Space::Model, Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1)), true);
    assert!(crossing(112.0, 106.0, 114.0, 108.0).is_empty(), "empty space between the line and the text");
    assert_eq!(crossing(131.0, 101.0, 133.0, 103.0), [h], "inside the filled triangle");
    assert!(crossing(137.0, 107.0, 139.0, 109.0).is_empty(), "beside the triangle's slope, outside its fill");
    let poly = [Vec2::new(121.0, 100.5), Vec2::new(122.0, 100.5), Vec2::new(122.0, 101.5), Vec2::new(121.0, 101.5)];
    assert_eq!(select_polygon(d, &Space::Model, &poly, true), [h], "a crossing polygon inside the text");
}

/// A block reference's fills (SOLIDs, TRACEs, solid hatches, arrowheads), which are drawn
/// without outlines, are hit on the closed boundary of what they cover: a crossing box over any
/// edge of a filled triangle selects the reference, and nothing joins one fill to the next.
#[test]
fn block_fills_are_hit_on_their_closed_outline() {
    use cadcraft_engine::doc::{Common, Solid};
    use cadcraft_engine::geom::Vec3;
    use cadcraft_engine::select::{hit_polylines, select_window};
    let mut s = Session::new();
    let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let mut solids = Vec::new();
    for x in [30.0, 50.0] {
        let corners = [v(x, 0.0), v(x + 10.0, 0.0), v(x, 10.0), v(x, 10.0)];
        solids.push(s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Solid(Solid { corners })).unwrap().hex());
    }
    s.execute("block", &json!({"name": "Fills", "base": [0, 0], "handles": solids})).unwrap();
    let r = s.execute("insert", &json!({"name": "Fills", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let polys = hit_polylines(d, d.entity(h).unwrap(), 0.01);
    assert_eq!(polys.len(), 2, "one outline per fill, none joining them: {polys:?}");
    for pl in &polys {
        assert_eq!(pl.first(), pl.last(), "each outline is closed: {pl:?}");
        assert!(pl.iter().all(|p| p.x <= 140.0 + 1e-9 || p.x >= 150.0 - 1e-9), "no point between the fills: {pl:?}");
    }
    let crossing = |x0: f64, y0: f64, x1: f64, y1: f64| select_window(d, &Space::Model, Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1)), true);
    assert_eq!(crossing(134.0, 99.0, 136.0, 101.0), [h], "over the bottom edge");
    assert_eq!(crossing(129.0, 104.0, 131.0, 106.0), [h], "over the left edge");
    assert_eq!(crossing(134.0, 104.0, 136.0, 106.0), [h], "over the slope");
    assert!(crossing(144.0, 99.0, 146.0, 101.0).is_empty(), "between the fills");
}

/// However many triangles a block's solid hatch is drawn with, the reference is hit on the hatch's
/// boundary, not on its bounding box, and a fence inside the fill crosses nothing (#3910).
#[test]
fn a_very_large_block_fill_is_not_hit_on_its_bounding_box() {
    use cadcraft_engine::select::{select_fence, select_window};
    let mut s = Session::new();
    let r = s.execute("rectang", &json!({"p1": [500, 0], "p2": [510, 10]})).unwrap()["handle"].clone();
    let made = s.execute("hatch", &json!({"handles": [r], "pattern": "SOLID"})).unwrap()["handle"].clone();
    let made = Handle::parse_hex(made.as_str().unwrap()).unwrap();
    let EntityKind::Hatch(mut hatch) = s.doc().unwrap().entity(made).unwrap().kind.clone() else { unreachable!() };
    // An L, empty at the top right, with a finely toothed left side: two triangles for each tooth.
    let teeth = 120_000;
    let corners = [(0.0, 0.0), (400.0, 0.0), (400.0, 200.0), (200.0, 200.0), (200.0, 400.0)];
    let left = (0..teeth).map(|i| (0.0005 * f64::from(i % 2), 400.0 - 400.0 * f64::from(i) / f64::from(teeth)));
    hatch.loops[0].vertices = corners.into_iter().chain(left).map(|(x, y)| PolyVertex { p: Vec2::new(x, y), ..Default::default() }).collect();
    hatch.loops[0].sources.clear();
    hatch.associative = false;
    let big = s.add_entity(EntityKind::Hatch(hatch)).unwrap();
    s.execute("block", &json!({"name": "Big", "base": [0, 0], "handles": [big.hex()]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Big", "at": [1000, 0]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let crossing = |x: f64, y: f64| select_window(d, &Space::Model, Bounds2::new(Vec2::new(x, y), Vec2::new(x, y)).expand(0.5), true);
    assert_eq!(crossing(1400.0, 100.0), [h], "over the right edge");
    assert!(crossing(1400.0, 300.0).is_empty(), "in the empty corner, over the right side of the bounding box");
    let inside = [Vec2::new(1050.0, 20.0), Vec2::new(1150.0, 380.0)];
    assert!(select_fence(d, &Space::Model, &inside).is_empty(), "inside the fill");
    // The fence kept the reference's lines alone, at the tolerance this window has too.
    assert_eq!(select_window(d, &Space::Model, Bounds2::from_points(inside), true), [h], "a window inside the fill");
}

/// A block reference is picked on its attributes only where ATTDISP shows them, as they are drawn:
/// Normal shows the visible attribute, ON also the invisible one, OFF neither.
#[test]
fn attribute_text_picks_only_what_attdisp_shows() {
    use cadcraft_engine::select::select_window;
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let shown = s.execute("attdef", &json!({"tag": "ID", "default": "A1", "at": [20, 0], "height": 2})).unwrap()["handle"].clone();
    let hidden =
        s.execute("attdef", &json!({"tag": "KEY", "default": "K9", "at": [20, 5], "height": 2, "invisible": true})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Tagged", "base": [0, 0], "handles": [l, shown, hidden]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Tagged", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    // A crossing box inside each attribute's text, well right of the block's line.
    let inside_shown = Bounds2::new(Vec2::new(121.0, 100.5), Vec2::new(122.0, 101.5));
    let inside_hidden = Bounds2::new(Vec2::new(121.0, 105.5), Vec2::new(122.0, 106.5));
    let picks = |s: &Session, bx: Bounds2| !select_window(s.doc().unwrap(), &Space::Model, bx, true).is_empty();
    assert!(picks(&s, inside_shown) && !picks(&s, inside_hidden), "Normal: the visible attribute only");
    s.cmdline("attdisp on").unwrap();
    assert!(picks(&s, inside_shown) && picks(&s, inside_hidden), "ON: both");
    s.cmdline("attdisp off").unwrap();
    assert!(!picks(&s, inside_shown) && !picks(&s, inside_hidden), "OFF: neither");
    // The block's own line is still there to pick.
    assert_eq!(pick(s.doc().unwrap(), &Space::Model, Vec2::new(105.0, 105.0), 0.01), Some(h));

    s.cmdline("attdisp normal").unwrap();
    s.execute("layer.new", &json!({"name": "Labels"})).unwrap();
    let d = s.doc_mut().unwrap();
    d.model.modify(h, |e| {
        let EntityKind::Insert(insert) = &mut e.kind else { panic!("expected block reference") };
        let attribute = insert.attribs.iter_mut().find(|a| a.tag == "ID").unwrap();
        attribute.props.layer = Some("Labels".into());
    });
    let frozen = ["Labels".to_string()];
    let text = inside_shown.center();
    assert_eq!(pick(d, &Space::Model, text, 0.01), Some(h));
    assert_eq!(cadcraft_engine::select::pick_in(d, &Space::Model, &frozen, text, 0.01), None);
    assert!(cadcraft_engine::select::select_window_in(d, &Space::Model, &frozen, inside_shown, true).is_empty());
}

/// Each copy of a block array (MINSERT rows and columns) is picked inside its text, as the first
/// one is.
#[test]
fn every_copy_of_a_block_array_is_picked_inside_its_text() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Word", "base": [0, 0], "handles": [t]})).unwrap();
    let r = s.execute("minsert", &json!({"name": "Word", "at": [100, 100], "rows": 2, "columns": 3, "rowSpacing": 20, "columnSpacing": 50})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let gap = turned_box(d, &text_def(d, "Word")).0 + Vec2::new(100.0, 100.0);
    for (col, row) in [(0.0, 0.0), (2.0, 0.0), (1.0, 1.0), (2.0, 1.0)] {
        let p = gap + Vec2::new(50.0 * col, 20.0 * row);
        assert_eq!(pick(d, &Space::Model, p, 0.01), Some(h), "copy in column {col}, row {row}");
    }
    assert_eq!(pick(d, &Space::Model, gap + Vec2::new(25.0, 10.0), 0.01), None, "between the copies");
}

/// So is the last copy of an array with more than 100,000 texts in it, also where the copies of
/// each row lie on top of each other.
#[test]
fn the_last_copy_of_a_very_large_block_array_is_picked_inside_its_text() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Word", "base": [0, 0], "handles": [t]})).unwrap();
    for (y, spacing) in [(100.0, 50.0), (-10_000.0, 0.0)] {
        let r = s
            .execute("minsert", &json!({"name": "Word", "at": [100, y], "rows": 400, "columns": 300, "rowSpacing": 20, "columnSpacing": spacing}))
            .unwrap();
        let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
        let d = s.doc().unwrap();
        let gap = turned_box(d, &text_def(d, "Word")).0 + Vec2::new(100.0 + spacing * 299.0, y + 20.0 * 399.0);
        assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "columns {spacing} apart");
    }
}

/// A constant attribute definition's value, which the block draws with its geometry, picks the
/// reference inside its text, as an attribute does.
#[test]
fn a_constant_attribute_value_is_picked_inside_its_text() {
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let a = s.execute("attdef", &json!({"tag": "KIND", "default": "I      I", "at": [20, 0], "height": 2})).unwrap()["handle"].clone();
    let ah = Handle::parse_hex(a.as_str().unwrap()).unwrap();
    s.doc_mut().unwrap().model.modify(ah, |e| {
        let EntityKind::AttDef(a) = &mut e.kind else { panic!("expected an attribute definition") };
        a.constant = true;
    });
    s.execute("block", &json!({"name": "Fixed", "base": [0, 0], "handles": [l, a]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Fixed", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Insert(ins) = &d.entity(h).unwrap().kind else { unreachable!() };
    assert!(ins.attribs.is_empty(), "a constant definition gives the reference no attribute");
    let def = d
        .block("Fixed")
        .unwrap()
        .entities
        .iter()
        .find_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a.text.clone()) } else { None })
        .unwrap();
    let gap = turned_box(d, &def).0 + Vec2::new(100.0, 100.0);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h));
    s.cmdline("attdisp off").unwrap();
    assert_eq!(pick(s.doc().unwrap(), &Space::Model, gap, 0.01), None, "ATTDISP Off hides it");
}

/// A turned text in a block, and the attribute of a turned reference, are picked inside the box
/// along their baseline, not in the empty corners of the upright box around them.
#[test]
fn turned_block_text_and_attributes_are_picked_in_their_turned_box() {
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [0, -10]]})).unwrap()["handles"][0].clone();
    let t = s.execute("text", &json!({"at": [20, 0], "height": 2, "text": "IIIIIIIIIIII", "rotation": 45})).unwrap()["handle"].clone();
    let a = s.execute("attdef", &json!({"tag": "ID", "default": "IIIIIIIIIIII", "at": [-30, 0], "height": 2})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Turned", "base": [0, 0], "handles": [l, t, a]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Turned", "at": [100, 100], "rotation": 30})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Insert(ins) = &d.entity(h).unwrap().kind else { unreachable!() };
    // The attribute, in drawing coordinates, turned 30 degrees with the reference.
    let (inside, corners) = turned_box(d, &ins.attribs[0].text);
    assert_eq!(pick(d, &Space::Model, inside, 0.01), Some(h), "inside the attribute");
    assert_eq!(pick(d, &Space::Model, corners[1], 0.01), None, "an empty corner of the attribute's upright box");
    // The block's text, turned 45 degrees in the block and 30 more by the reference.
    let mut text = text_def(d, "Turned");
    text.rotation += 30f64.to_radians();
    // Left-justified: placed by its insertion point alone.
    assert!(text.align_pt.is_none());
    text.insert = (text.insert.xy().rotate(30f64.to_radians()) + Vec2::new(100.0, 100.0)).to3(0.0);
    let (inside, corners) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, inside, 0.01), Some(h), "inside the block's text");
    assert_eq!(pick(d, &Space::Model, corners[1], 0.01), None, "an empty corner of the text's upright box");
}

/// A dimension's text background (DIMTFILL), which is drawn without an outline, is hit on its
/// closed boundary, not on its two triangles read as one polyline (whose diagonal crosses the text).
#[test]
fn a_dimension_text_background_is_hit_on_its_outline() {
    use cadcraft_engine::select::hit_polylines;
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "DIMTFILL", "value": 1})).unwrap();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30], "text": "16.00"})).unwrap();
    let d = s.doc().unwrap();
    let dim = d.model.iter().last().unwrap();
    let list = render::build_entities_in_viewport(d, std::iter::once(&**dim), &render::Options { text: false, ..Default::default() }, &[]);
    let mask = list.prims.iter().find(|p| p.kind == render::Kind::Mask).expect("a text background");
    let tris = list.points(mask).to_vec();
    let polys = hit_polylines(d, dim, 0.01);
    assert!(!polys.contains(&tris), "not the triangle list as a polyline: {polys:?}");
    assert!(polys.iter().any(|pl| pl.len() > 3 && pl.first() == pl.last() && tris.iter().all(|q| pl.contains(q))), "one closed outline: {polys:?}");
}

/// A crossing polygon wholly inside a wipeout in a block selects the reference, as a crossing
/// window there does.
#[test]
fn a_crossing_polygon_inside_a_block_wipeout_selects_the_reference() {
    use cadcraft_engine::select::{select_polygon, select_window};
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let w = s.execute("wipeout", &json!({"points": [[20, 0], [30, 0], [30, 10], [20, 10]]})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Masked", "base": [0, 0], "handles": [l, w]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Masked", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let bx = Bounds2::new(Vec2::new(124.0, 104.0), Vec2::new(126.0, 106.0));
    assert_eq!(select_window(d, &Space::Model, bx, true), [h], "a crossing window");
    let poly = [Vec2::new(124.0, 104.0), Vec2::new(126.0, 104.0), Vec2::new(125.0, 106.0)];
    assert_eq!(select_polygon(d, &Space::Model, &poly, true), [h], "a crossing polygon");
}

/// Text in a block reference nested in another block (the copy drawn through each level's
/// placement) picks the outer reference inside its box, as text one level up does.
#[test]
fn text_of_a_nested_block_reference_is_picked_inside_its_box() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Word", "base": [0, 0], "handles": [t]})).unwrap();
    let l = s.execute("line", &json!({"points": [[0, 0], [10, 10]]})).unwrap()["handles"][0].clone();
    let inner = s.execute("insert", &json!({"name": "Word", "at": [20, 0], "rotation": 90})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [l, inner]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Holder", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    // The word's box, turned a quarter with the inner reference and moved with both.
    let mut text = text_def(d, "Word");
    text.rotation += std::f64::consts::FRAC_PI_2;
    text.insert = (text.insert.xy().rotate(std::f64::consts::FRAC_PI_2) + Vec2::new(120.0, 100.0)).to3(0.0);
    let (gap, corners) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the nested text");
    assert_eq!(pick(d, &Space::Model, gap + (corners[2] - corners[0]) * 2.0, 0.01), None, "well past the nested text");
}

/// Nested text with "Match orientation to layout" on is drawn upright whatever its stored
/// rotation, so it is picked inside its upright box, not inside the box its stored rotation
/// would turn.
#[test]
fn nested_text_matching_layout_orientation_is_picked_upright() {
    use cadcraft_engine::doc::RawTag;
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I", "rotation": 90})).unwrap()["handle"].clone();
    let th = Handle::parse_hex(t.as_str().unwrap()).unwrap();
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    s.doc_mut().unwrap().modify_entity(th, |e| e.common.xdata = vec![tag(1001, "AcadAnnoPO"), tag(1070, "1")]).unwrap();
    s.execute("block", &json!({"name": "Word", "base": [0, 0], "handles": [t]})).unwrap();
    let l = s.execute("line", &json!({"points": [[0, -20], [40, 20]]})).unwrap()["handles"][0].clone();
    let inner = s.execute("insert", &json!({"name": "Word", "at": [20, 0]})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [l, inner]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Holder", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let mut text = text_def(d, "Word");
    text.insert = (text.insert.xy() + Vec2::new(120.0, 100.0)).to3(0.0);
    let mut upright = text.clone();
    upright.rotation = 0.0;
    let (gap, _) = turned_box(d, &upright);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the upright text");
    let (turned_gap, _) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, turned_gap, 0.01), None, "inside the box the stored rotation would turn");
}

/// A block's own text is still picked inside its box when a block array nested after it has
/// more text than one pick looks at: the text past the limit is left out, not the text before it.
#[test]
fn block_text_is_picked_inside_its_box_beside_a_huge_nested_array() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Dot", "base": [0, 0], "handles": [t]})).unwrap();
    let word = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    let grid = s
        .execute("minsert", &json!({"name": "Dot", "at": [0, -1000], "rows": 10, "columns": 10000, "rowSpacing": -10, "columnSpacing": 10}))
        .unwrap()["handle"]
        .clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [word, grid]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Holder", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let mut text = text_def(d, "Holder");
    text.insert = (text.insert.xy() + Vec2::new(100.0, 100.0)).to3(0.0);
    let (gap, _) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the block's own text");
}

/// The same with the array listed before the text in the block: a block's own text is boxed
/// before the references nested in it, whatever their order.
#[test]
fn block_text_is_picked_inside_its_box_after_a_huge_nested_array() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Dot", "base": [0, 0], "handles": [t]})).unwrap();
    let word = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    let grid = s
        .execute("minsert", &json!({"name": "Dot", "at": [0, -1000], "rows": 10, "columns": 10000, "rowSpacing": -10, "columnSpacing": 10}))
        .unwrap()["handle"]
        .clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [grid, word]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Holder", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let mut text = text_def(d, "Holder");
    text.insert = (text.insert.xy() + Vec2::new(100.0, 100.0)).to3(0.0);
    let (gap, _) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the block's own text");
}

/// Every copy of a block array keeps its own text boxed when the block also holds a huge nested
/// array: the nested references take their work after the boxes of all copies are placed.
#[test]
fn every_copy_of_a_block_array_keeps_its_text_boxed_beside_a_huge_nested_array() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Dot", "base": [0, 0], "handles": [t]})).unwrap();
    let word = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    let grid = s
        .execute("minsert", &json!({"name": "Dot", "at": [0, -1000], "rows": 10, "columns": 10000, "rowSpacing": -10, "columnSpacing": 10}))
        .unwrap()["handle"]
        .clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [word, grid]})).unwrap();
    let r =
        s.execute("minsert", &json!({"name": "Holder", "at": [100, 100], "rows": 1, "columns": 2, "rowSpacing": 0, "columnSpacing": 500})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    for (copy, dx) in [(1, 100.0), (2, 600.0)] {
        let mut text = text_def(d, "Holder");
        text.insert = (text.insert.xy() + Vec2::new(dx, 100.0)).to3(0.0);
        let (gap, _) = turned_box(d, &text);
        assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the block's own text in copy {copy}");
    }
}

/// A huge block array whose block holds only a nested reference (no box of its own to place) is
/// picked in bounded time: every copy walked takes work.
#[test]
fn a_huge_block_array_of_a_nested_reference_is_picked_in_bounded_time() {
    let mut s = Session::new();
    let t = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Word", "base": [0, 0], "handles": [t]})).unwrap();
    let inner = s.execute("insert", &json!({"name": "Word", "at": [0, 0]})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Holder", "base": [0, 0], "handles": [inner]})).unwrap();
    let r = s
        .execute("minsert", &json!({"name": "Holder", "at": [100, 100], "rows": 10000, "columns": 10000, "rowSpacing": 10, "columnSpacing": 10}))
        .unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let mut text = text_def(d, "Word");
    text.insert = (text.insert.xy() + Vec2::new(100.0, 100.0)).to3(0.0);
    let (gap, _) = turned_box(d, &text);
    let started = std::time::Instant::now();
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the first copy's text");
    assert!(started.elapsed() < std::time::Duration::from_secs(30), "the pick walks only the work it is allowed");
}

/// A block of 100,000 or more objects keeps its own text boxed wherever the text is listed: the
/// block's own objects are scanned whole, not against the work the nested blocks may take.
#[test]
fn text_after_a_hundred_thousand_objects_of_a_block_is_picked_inside_its_box() {
    let mut s = Session::new();
    let points: Vec<_> = (0..=100_000).map(|i| json!([f64::from(i) * 0.001, 500])).collect();
    let lines = s.execute("line", &json!({"points": points})).unwrap()["handles"].clone();
    let word = s.execute("text", &json!({"at": [0, 0], "height": 2, "text": "I      I"})).unwrap()["handle"].clone();
    let mut handles = lines.as_array().unwrap().clone();
    handles.push(word);
    s.execute("block", &json!({"name": "Big", "base": [0, 0], "handles": handles})).unwrap();
    let r = s.execute("insert", &json!({"name": "Big", "at": [100, 100]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let d = s.doc().unwrap();
    let mut text = text_def(d, "Big");
    text.insert = (text.insert.xy() + Vec2::new(100.0, 100.0)).to3(0.0);
    let (gap, _) = turned_box(d, &text);
    assert_eq!(pick(d, &Space::Model, gap, 0.01), Some(h), "between the letters of the block's own text");
}

/// The handle a drawing command reports for the one object it added.
fn added(r: &serde_json::Value) -> Handle {
    let v = r.get("handle").unwrap_or(&r["handles"][0]);
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

/// A line beside a single-line text, in the room the document's box for the text keeps past its
/// letters, is picked there although the text is drawn over it; the text is picked on its letters.
#[test]
fn a_line_beside_a_text_is_picked_in_the_room_past_its_letters() {
    use cadcraft_engine::doc::entity_bounds;
    // Narrow letters: the document's box allows each the widest glyph's room.
    let text = |j: &str| json!({"at": [0, 0], "text": "illi lil", "height": 1.0, "justify": j});
    for j in ["L", "C", "R"] {
        // Where the letters are and how far the document's box reaches past them.
        let mut s = Session::new();
        s.execute("text", &text(j)).unwrap();
        let d = s.doc().unwrap();
        let e = d.model.iter().last().unwrap();
        let EntityKind::Text(t) = &e.kind else { panic!("a text") };
        let (sh, _) = render::place_text_entity(d, t, &t.value);
        let ink = Bounds2::from_points(sh.strokes.iter().flatten().chain(sh.glyphs.iter().flatten().flatten()).copied());
        let doc_box = entity_bounds(d, e, 0);
        let (right, left) = (doc_box.max.x - ink.max.x, ink.min.x - doc_box.min.x);
        let room = right.max(left);
        assert!(room > 1.0, "{j}: the document's box reaches past the letters ({doc_box:?} around {ink:?})");
        let x = if right >= left { ink.max.x + room / 2.0 } else { ink.min.x - room / 2.0 };
        let p = Vec2::new(x, ink.center().y);

        // The same text, drawn after a line through that room.
        let mut s = Session::new();
        let line = added(&s.execute("line", &json!({"points": [[x, -2.0], [x, 3.0]]})).unwrap());
        let h = added(&s.execute("text", &text(j)).unwrap());
        let d = s.doc().unwrap();
        assert_eq!(pick(d, &Space::Model, p, 0.05), Some(line), "{j}: the line beside the letters");
        assert_eq!(pick(d, &Space::Model, ink.center(), 0.05), Some(h), "{j}: the text on its letters");
    }
}

/// A Fit text runs from its first point to its second whatever rotation is stored: it is picked
/// along that line, not in the empty corners of the upright box around it.
#[test]
fn a_fit_text_is_picked_along_its_points_only() {
    use cadcraft_engine::doc::{Common, Drawing, HAlign, Text, VAlign};
    use cadcraft_engine::geom::Vec3;
    let mut d = Drawing::new_metric();
    let t = Text {
        insert: Vec3::new(0.0, 0.0, 0.0),
        align_pt: Some(Vec3::new(20.0, 20.0, 0.0)),
        height: 1.0,
        value: "FIT ALONG".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Fit,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    let h = d.add(&Space::Model, Common::default(), EntityKind::Text(t)).unwrap();
    // Half a height above the middle of the baseline, across it.
    let on = Vec2::new(10.0, 10.0) + Vec2::new(-0.5, 0.5).normalized() * 0.5;
    assert_eq!(pick(&d, &Space::Model, on, 0.05), Some(h), "on the text");
    assert_eq!(pick(&d, &Space::Model, Vec2::new(15.0, 3.0), 0.05), None, "in the empty corner below the line");
}

/// A paper-space dimension whose negative DIMLFAC scales its number there is picked on the
/// scaled number it draws, not on the box of the unscaled one.
#[test]
fn paper_space_dimension_text_is_picked_on_its_scaled_number() {
    let mut s = Session::new();
    s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    let r = s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().or_else(|| r["handles"][0].as_str()).unwrap()).unwrap();
    s.execute("dimoverride", &json!({"handles": [h.hex()], "DIMLFAC": -1000})).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Dimension(dm) = &d.entity(h).unwrap().kind else { panic!("not a dimension") };
    let text_box = |g: render::DimGeometry| {
        let b = Bounds2::from_points(g.text.iter().flatten().chain(g.text_glyphs.iter().flatten().flatten()).map(|q| q.rotate(-g.text_angle)));
        (b.center().rotate(g.text_angle), Vec2::new(b.width() / 2.0, b.height() / 2.0), g.text_angle)
    };
    let (c, half, angle) = text_box(render::dimension_in_space(d, dm, true));
    let (_, unscaled, _) = text_box(render::dimension_in(d, dm));
    assert!(half.x > unscaled.x, "the scaled number is wider: {half:?} vs {unscaled:?}");
    // Inside the drawn number, beyond the unscaled number's box.
    let p = at(c, half, angle, (1.0 + unscaled.x / half.x) / 2.0, 0.0);
    assert_eq!(pick(d, &Space::Paper("Layout1".into()), p, half.y * 0.01), Some(h));
}

/// Every copy of a block array shows the attributes, so each is picked anywhere on its words (#4393).
#[test]
fn attributes_are_picked_at_every_copy_of_an_array() {
    let mut s = Session::new();
    let l = s.execute("line", &json!({"points": [[0, 0], [0, -10]]})).unwrap()["handles"][0].clone();
    let a = s.execute("attdef", &json!({"tag": "ID", "default": "IIIIIIIIIIII", "at": [-30, 0], "height": 2})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "Tagged", "base": [0, 0], "handles": [l, a]})).unwrap();
    let r = s.execute("insert", &json!({"name": "Tagged", "at": [100, 100], "rotation": 30})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::Insert(i) = &mut e.kind else { unreachable!() };
            (i.rows, i.cols, i.row_spacing, i.col_spacing) = (2, 2, 50.0, 80.0);
        })
        .unwrap();
    // The attributes are drawn also when the block is missing.
    for block in ["Tagged", "Gone"] {
        let named = |e: &mut cadcraft_doc::Entity| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.block = block.into()
            }
        };
        s.doc_mut().unwrap().modify_entity(h, named).unwrap();
        let d = s.doc().unwrap();
        let EntityKind::Insert(ins) = &d.entity(h).unwrap().kind else { unreachable!() };
        let (inside, _) = turned_box(d, &ins.attribs[0].text);
        for (row, col) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            assert_eq!(pick(d, &Space::Model, inside + ins.copy_offset(row, col), 0.01), Some(h), "{block}: copy {row}, {col}");
        }
    }
    // With the layer of the reference off, attributes on a layer that is on are still drawn.
    s.execute("layer.new", &json!({"name": "Hidden"})).unwrap();
    let hide = |e: &mut cadcraft_doc::Entity| {
        e.common.layer = "Hidden".into();
        let EntityKind::Insert(i) = &mut e.kind else { unreachable!() };
        i.block = "Tagged".into();
        i.attribs[0].props.layer = Some("0".into());
    };
    s.doc_mut().unwrap().modify_entity(h, hide).unwrap();
    s.execute("layer.set", &json!({"name": "Hidden", "on": false})).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Insert(ins) = &d.entity(h).unwrap().kind else { unreachable!() };
    let (inside, _) = turned_box(d, &ins.attribs[0].text);
    assert_eq!(pick(d, &Space::Model, inside + ins.copy_offset(1, 1), 0.01), Some(h), "the layer of the reference is off");
}

/// The box of a wrapped MTEXT can count a line that is not drawn: a click, a crossing window or a
/// fence in that empty space takes the line drawn there, and one on the words takes the text.
#[test]
fn the_empty_space_below_a_wrapped_mtext_selects_nothing_of_it() {
    use cadcraft_engine::select::{select_fence, select_polygon, select_window};
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, -2.5], [10, -2.5]]})).unwrap();
    let line = s.doc().unwrap().model.last().unwrap().handle;
    s.execute("mtext", &json!({"at": [0, 0], "text": "SECTION A-A", "height": 1, "width": 10})).unwrap();
    let e = s.doc().unwrap().model.last().unwrap().clone();
    let (d, m, note) = (s.doc().unwrap(), &Space::Model, e.handle);
    assert!(cadcraft_engine::doc::entity_bounds(d, &e, 0).min.y < -2.6, "the box counts a second line");

    let window = |lo: f64, hi: f64| Bounds2::new(Vec2::new(4.0, lo), Vec2::new(5.0, hi));
    let v = Vec2::new;
    assert_eq!(pick(d, m, v(5.0, -2.5), 0.1), Some(line));
    assert_eq!(select_window(d, m, window(-2.6, -2.2), true), [line]);
    assert_eq!(select_fence(d, m, &[v(5.0, -2.8), v(5.0, -2.2)]), [line]);
    assert_eq!(select_polygon(d, m, &[v(4.0, -2.6), v(5.0, -2.6), v(4.5, -2.2)], true), [line]);

    assert_eq!(pick(d, m, v(4.9, -0.5), 0.01), Some(note), "between the words");
    assert_eq!(select_window(d, m, window(-0.6, -0.4), true), [note], "inside the words");
    assert_eq!(select_fence(d, m, &[v(5.0, -1.8), v(5.0, 1.0)]), [note], "across the words");
}

/// The background of an MTEXT hides what is behind it, so below the letters it selects the note,
/// not the hidden line, whichever way the note is turned. One that is off hides nothing. A window
/// that must hold the note has to hold its letters only.
#[test]
fn the_background_of_an_mtext_selects_it_below_the_letters() {
    use cadcraft_engine::doc::MTextBackground;
    use cadcraft_engine::select::{select_polygon, select_window};
    for (mask, turn) in [(0, 0.0), (1, 0.0), (2, 0.0), (2, 0.5)] {
        let at = |x: f64, y: f64| Vec2::new(x, y).rotate(turn);
        let mut s = Session::new();
        let (a, b) = (at(0.0, -1.3), at(10.0, -1.3));
        s.execute("line", &json!({"points": [[a.x, a.y], [b.x, b.y]]})).unwrap();
        let line = s.doc().unwrap().model.last().unwrap().handle;
        s.execute("mtext", &json!({"at": [0, 0], "text": "SECTION A-A", "height": 1, "width": 10})).unwrap();
        let note = s.doc().unwrap().model.last().unwrap().handle;
        let background = Some(MTextBackground { mask, color: None, scale: 1.5 });
        s.doc_mut()
            .unwrap()
            .modify_entity(note, |e| {
                let EntityKind::MText(t) = &mut e.kind else { panic!() };
                (t.background, t.rotation) = (background, turn);
            })
            .unwrap();
        let (d, m, what) = (s.doc().unwrap(), &Space::Model, format!("mask {mask}, turned {turn}"));

        assert_eq!(pick(d, m, at(5.0, -1.3), 0.1), Some(if mask == 0 { line } else { note }), "{what}");
        let edge = [at(4.0, -1.7), at(5.0, -1.7), at(4.5, -1.2)];
        assert_eq!(select_polygon(d, m, &edge, true).contains(&note), mask != 0, "{what}");
        if turn == 0.0 {
            let below = Bounds2::new(Vec2::new(4.0, -1.4), Vec2::new(5.0, -1.2));
            assert_eq!(select_window(d, m, below, true).contains(&note), mask != 0, "{what}");
            let letters = Bounds2::new(Vec2::new(-0.2, -1.2), Vec2::new(10.2, 0.2));
            assert_eq!(select_window(d, m, letters, false), [note], "{what}: the letters are enough");
        }
    }
}
