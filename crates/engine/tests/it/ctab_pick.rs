//! #2412: a text with a CTAB field is hit and selected where it is drawn, which is as wide as
//! the name of the tab it is shown on (a long layout name), not as the text it was saved with.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject};
use cadcraft_engine::doc::{
    Attrib, Block, BlockBoundsCache, Common, Drawing, Entity, EntityKind, Handle, Insert, Layout, RawTag, Space, Text, entity_bounds_cached,
};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
use cadcraft_engine::select::{self, Sight};
use serde_json::json;

/// Far longer than the `MODEL` the text was saved with.
const LONG: &str = "SHEET-A-VERY-LONG-LAYOUT-NAME-0001";
const CODE: &str = "\\AcVar ctab \\f \"%tc1\"";

fn tag(code: i32, value: &str) -> RawTag {
    RawTag { code, value: value.into() }
}

/// A drawing with the layout `LONG` and, in `space`, a text that says `MODEL` through a CTAB
/// field. Returns it with the text's handle.
fn drawing_with_field_text(space: &Space) -> (Drawing, Handle) {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new(LONG, 10));
    let text = Text {
        insert: Vec3::new(10.0, 20.0, 0.0),
        align_pt: None,
        height: 5.0,
        value: "MODEL".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    };
    let h = d.add(space, Common::default(), EntityKind::Text(text)).unwrap();
    attach_field(&mut d, h);
    (d, h)
}

/// Gives the object `h` a CTAB field that cached `MODEL`.
fn attach_field(d: &mut Drawing, h: Handle) {
    let (dict, fields, field, child) = (d.new_handle(), d.new_handle(), d.new_handle(), d.new_handle());
    let object = |handle, kind: &str, tags| ForeignObject { handle, kind: kind.into(), tags };
    let f = Arc::make_mut(&mut d.foreign);
    f.objects.push(object(dict, "DICTIONARY", vec![tag(5, &dict.hex()), tag(330, &h.hex()), tag(3, "ACAD_FIELD"), tag(350, &fields.hex())]));
    f.objects.push(object(fields, "DICTIONARY", vec![tag(5, &fields.hex()), tag(330, &dict.hex()), tag(3, "TEXT"), tag(350, &field.hex())]));
    f.objects.push(object(
        field,
        "FIELD",
        vec![
            tag(5, &field.hex()),
            tag(330, &fields.hex()),
            tag(1, "_text"),
            tag(2, "%<\\_FldIdx 0>%"),
            tag(90, "1"),
            tag(360, &child.hex()),
            tag(97, "0"),
            tag(301, ""),
        ],
    ));
    f.objects.push(object(
        child,
        "FIELD",
        vec![tag(5, &child.hex()), tag(330, &field.hex()), tag(1, "AcVar"), tag(2, CODE), tag(90, "0"), tag(97, "0"), tag(301, "MODEL")],
    ));
    f.entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
}

/// The text's box as it reads on `tab`, and a point just inside the right end of the letters
/// drawn there (a click picks single-line text by what it draws, not by its document box).
fn tail_on(d: &Drawing, h: Handle, tab: &str) -> (Bounds2, Vec2) {
    let e = d.entity(h).unwrap();
    let b = entity_bounds_cached(d, e, 0, &mut BlockBoundsCache::on_tab(tab));
    let EntityKind::Text(t) = &e.kind else { panic!("not a text") };
    // The field's `%tc1` format writes the name in capitals.
    let shaped = cadcraft_engine::render::place_text_entity(d, t, &tab.to_uppercase()).0;
    let drawn = Bounds2::from_points(shaped.strokes.into_iter().chain(shaped.glyphs.into_iter().flatten()).flatten());
    (b, Vec2::new(drawn.max.x - 1.0, (drawn.min.y + drawn.max.y) * 0.5))
}

#[test]
fn a_small_drawing_picks_and_windows_the_tail_of_a_long_tab_name() {
    let space = Space::Paper(LONG.into());
    let (d, h) = drawing_with_field_text(&space);
    let (b, tail) = tail_on(&d, h, LONG);
    let model = entity_bounds_cached(&d, d.entity(h).unwrap(), 0, &mut BlockBoundsCache::default());
    assert!(b.max.x > model.max.x + 20.0, "the long name makes the text wider than the saved one");
    // Too few objects for a spatial index: the bounds are measured per object.
    assert!(cadcraft_engine::spatial::index(&d, &space).is_none());
    assert_eq!(select::pick_in(&d, &space, Sight::default(), tail, 0.5), Some(h), "pick");
    let tail_box = Bounds2::new(tail - Vec2::new(0.5, 0.5), tail + Vec2::new(0.5, 0.5));
    assert_eq!(select::select_window_in(&d, &space, Sight::default(), tail_box, true), vec![h], "crossing window");
    assert!(select::select_window_in(&d, &space, Sight::default(), tail_box, false).is_empty(), "a window must contain the text");
    assert_eq!(select::pick_all_in(&d, &space, Sight::default(), tail, 0.5), vec![h], "pick all");
}

#[test]
fn inside_a_viewport_picking_reads_the_text_on_the_layout_it_is_drawn_on() {
    let (d, h) = drawing_with_field_text(&Space::Model);
    let mut s = Session::new();
    s.open_drawing(d, "t", None);
    s.execute("layout.set", &json!({ "name": LONG })).unwrap();
    let vp = s.execute("mview", &json!({ "p1": [0, 0], "p2": [200, 100] })).unwrap();
    let vh = vp["viewports"][0].as_str().unwrap().to_string();
    s.execute("viewport.set", &json!({ "handle": vh, "scale": "1:1", "center": [100, 50] })).unwrap();
    s.execute("mspace", &json!({ "handle": vh })).unwrap();
    let d = s.doc().unwrap();
    let (b, tail) = tail_on(d, h, LONG);
    let (_, model_tail) = tail_on(d, h, "Model");
    assert!(tail.x > model_tail.x + 20.0);
    // The viewport draws the text with the layout's name; picking and selecting agree.
    assert_eq!(s.pick_object(&Space::Model, tail, 0.5).unwrap(), Some(h), "pick");
    assert_eq!(s.pick_candidates(tail), vec![h], "pick all");
    let window = Bounds2::new(b.min - Vec2::new(1.0, 1.0), b.max + Vec2::new(1.0, 1.0));
    assert_eq!(select::select_window_in(d, &Space::Model, s.sight(), window, false), vec![h], "window");
    // A W window of the SelectMode (WINDOW, then ENTER) takes the long text the same way.
    let mut mode = select::SelectMode::from_keyword("w").unwrap();
    mode.push(window.min);
    mode.push(window.max);
    assert_eq!(mode.select_in(d, &Space::Model, s.sight()), Some(vec![h]), "W window");
    // A W window that holds the text as the Model tab names it (narrower) but not as the viewport
    // draws it takes nothing through the viewport.
    let (narrow, _) = tail_on(d, h, "Model");
    let mut small = select::SelectMode::from_keyword("w").unwrap();
    small.push(narrow.min - Vec2::new(1.0, 1.0));
    small.push(narrow.max + Vec2::new(1.0, 1.0));
    assert_eq!(small.select_in(d, &Space::Model, s.sight()), Some(Vec::new()), "W window short of the drawn text");
    assert_eq!(small.select_in(d, &Space::Model, Sight::default()), Some(vec![h]), "on the Model tab it holds the text");
    s.execute("pspace", &json!({})).unwrap();
    // Back on the sheet (not through the viewport) model space reads on its own tab.
    assert_eq!(s.pick_object(&Space::Model, tail, 0.5).unwrap(), None);
}

/// An empty text with a CTAB field that cached nothing draws the tab's name, so it has that
/// name's extents and is picked by its letters.
#[test]
fn an_empty_text_with_an_uncached_field_is_bounded_and_picked_where_it_shows_the_tab() {
    let space = Space::Paper(LONG.into());
    let (mut d, h) = drawing_with_field_text(&space);
    d.modify_entity(h, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            t.value.clear();
        }
    })
    .unwrap();
    for o in Arc::make_mut(&mut d.foreign).objects.iter_mut().filter(|o| o.kind == "FIELD") {
        for t in o.tags.iter_mut().filter(|t| t.code == 301) {
            t.value.clear();
        }
    }
    let e = d.entity(h).unwrap();
    let b = entity_bounds_cached(&d, e, 0, &mut BlockBoundsCache::on_tab(LONG));
    assert!(!b.is_empty() && b.width() > b.height(), "no bounds");
    assert!(!d.extents(&space).is_empty(), "not in the extents");
    let mut shown = match &e.kind {
        EntityKind::Text(t) => t.clone(),
        _ => panic!("not a text"),
    };
    shown.value = LONG.into();
    let shaped = cadcraft_engine::render::place_text_entity(&d, &shown, LONG).0;
    let drawn = Bounds2::from_points(shaped.strokes.into_iter().chain(shaped.glyphs.into_iter().flatten()).flatten());
    let tail = Vec2::new(drawn.max.x - 1.0, (drawn.min.y + drawn.max.y) * 0.5);
    assert_eq!(select::pick_in(&d, &space, Sight::default(), tail, 0.5), Some(h), "pick");
}

/// A constant attribute definition of a block is picked where the tab's name draws it.
#[test]
fn a_reference_is_picked_by_the_tail_of_its_constant_attribute_field() {
    let space = Space::Paper(LONG.into());
    let (mut d, th) = drawing_with_field_text(&space);
    let Some(EntityKind::Text(text)) = d.entity(th).map(|e| e.kind.clone()) else { panic!("not a text") };
    d.remove_entity(th);
    let ah = d.new_handle();
    let def = Attrib {
        tag: "Sheet".into(),
        text: Text { insert: Vec3::ZERO, ..text },
        invisible: false,
        constant: true,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    let mut block = Block::new("TB");
    block.entities.push(Entity { handle: ah, common: Common::default(), kind: EntityKind::AttDef(def) });
    d.blocks.insert("TB".into(), Arc::new(block));
    attach_field(&mut d, ah);
    let insert = Insert {
        block: "TB".into(),
        insert: Vec3::new(0.0, 50.0, 0.0),
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    let h = d.add(&space, Common::default(), EntityKind::Insert(insert)).unwrap();
    // Where the reference draws the letters: the definition's text, moved by the insertion point.
    let Some(EntityKind::AttDef(a)) = d.blocks["TB"].entities.iter().next().map(|e| &e.kind) else { panic!("no definition") };
    let placed = Text { insert: Vec3::new(0.0, 50.0, 0.0), ..a.text.clone() };
    let letters = |value: &str| {
        let shaped = cadcraft_engine::render::place_text_entity(&d, &placed, value).0;
        Bounds2::from_points(shaped.strokes.into_iter().chain(shaped.glyphs.into_iter().flatten()).flatten())
    };
    // The definition says `MODEL`; the field shows the tab, far wider.
    let (drawn, long) = (letters("MODEL"), letters(LONG));
    assert!(long.max.x > drawn.max.x + 20.0);
    let tail = Vec2::new(long.max.x - 1.0, (long.min.y + long.max.y) * 0.5);
    assert_eq!(select::pick_in(&d, &space, Sight::default(), tail, 0.5), Some(h), "pick");
}

#[test]
fn an_empty_mtext_with_a_field_is_picked_by_its_letters_not_its_empty_frame() {
    let space = Space::Paper(LONG.into());
    let (mut d, h) = drawing_with_field_text(&space);
    let mut m = cadcraft_engine::doc::MText {
        insert: Vec3::new(10.0, 20.0, 0.0),
        height: 2.5,
        width: 500.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: String::new(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    d.modify_entity(h, |e| e.kind = EntityKind::MText(m.clone())).unwrap();
    let f = Arc::make_mut(&mut d.foreign);
    f.text_values.insert(h, String::new());
    for o in f.objects.iter_mut().filter(|o| o.kind == "FIELD") {
        for t in o.tags.iter_mut().filter(|t| t.code == 301) {
            t.value.clear();
        }
    }
    let b = entity_bounds_cached(&d, d.entity(h).unwrap(), 0, &mut BlockBoundsCache::on_tab(LONG));
    assert!(!b.is_empty());
    m.contents = LONG.into();
    let strokes = cadcraft_engine::render::layout_mtext_entity(&d, &m).strokes;
    let p = strokes.iter().flatten().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    assert_eq!(select::pick_in(&d, &space, Sight::default(), *p, 0.1), Some(h));
    assert_eq!(select::pick_in(&d, &space, Sight::default(), Vec2::new(490.0, 19.0), 0.1), None);
}
