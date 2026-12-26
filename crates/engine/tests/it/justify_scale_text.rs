//! JUSTIFYTEXT keeps the text where it is drawn; SCALETEXT scales its height about a base point (#3033).

use cadcraft_doc::{Drawing, EntityKind, HAlign, Handle, MText, Text, VAlign};
use cadcraft_engine::Session;
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

const ALL: [&str; 15] = ["Left", "Align", "Fit", "Center", "Middle", "Right", "TL", "TC", "TR", "ML", "MC", "MR", "BL", "BC", "BR"];

/// The justification TEXT's option of that name stands for.
fn expect(name: &str) -> (HAlign, VAlign) {
    match name {
        "Left" => (HAlign::Left, VAlign::Baseline),
        "Align" => (HAlign::Aligned, VAlign::Baseline),
        "Fit" => (HAlign::Fit, VAlign::Baseline),
        "Center" => (HAlign::Center, VAlign::Baseline),
        "Middle" => (HAlign::Middle, VAlign::Baseline),
        "Right" => (HAlign::Right, VAlign::Baseline),
        n => {
            let h = match &n[1..] {
                "L" => HAlign::Left,
                "C" => HAlign::Center,
                _ => HAlign::Right,
            };
            let v = match &n[..1] {
                "T" => VAlign::Top,
                "M" => VAlign::Middle,
                _ => VAlign::Bottom,
            };
            (h, v)
        }
    }
}

fn handle(v: &Value) -> Handle {
    let h = v.get("handle").or_else(|| v.get("handles").and_then(|a| a.get(0))).unwrap_or_else(|| panic!("no handle in {v}"));
    Handle::parse_hex(h.as_str().unwrap()).unwrap()
}

fn text_of(s: &Session, h: Handle) -> Text {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Text(t) => t.clone(),
        EntityKind::AttDef(a) => a.text.clone(),
        k => panic!("not text: {k:?}"),
    }
}

fn mtext_of(s: &Session, h: Handle) -> MText {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::MText(m) => m.clone(),
        k => panic!("not mtext: {k:?}"),
    }
}

/// Every point of what the TEXT draws.
fn ink(d: &Drawing, t: &Text) -> Vec<Vec2> {
    cadcraft_render::place_text_entity(d, t, &t.value).0.strokes.into_iter().flatten().collect()
}

fn mink(d: &Drawing, m: &MText) -> Vec<Vec2> {
    cadcraft_render::layout_mtext_entity(d, m).strokes.into_iter().flatten().collect()
}

fn same(a: &[Vec2], b: &[Vec2], what: &str) {
    assert!(!a.is_empty(), "{what}: draws nothing");
    assert_eq!(a.len(), b.len(), "{what}");
    for (p, q) in a.iter().zip(b) {
        assert!(p.dist(*q) < 1e-6, "{what}: {p:?} moved to {q:?}");
    }
}

fn session_with_text(p: Value) -> (Session, Handle) {
    let mut s = Session::new();
    let h = handle(&s.execute("text", &p).unwrap());
    (s, h)
}

#[test]
fn justifytext_keeps_text_drawn_where_it_is_for_every_justification() {
    let (mut s, h) = session_with_text(json!({"at": [10, 5], "text": "Hello, World", "height": 2.5, "rotation": 30}));
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.width_factor = 0.8;
                t.oblique = 0.2;
            }
        })
        .unwrap();
    let before = ink(s.doc().unwrap(), &text_of(&s, h));
    // Round and round through every justification, each from the one before.
    for name in ALL.iter().chain(ALL.iter().rev()) {
        s.execute("justifytext", &json!({"handles": [h.hex()], "justify": name})).unwrap();
        let t = text_of(&s, h);
        same(&before, &ink(s.doc().unwrap(), &t), name);
        let (ha, va) = expect(name);
        assert_eq!((t.halign, t.valign), (ha, if matches!(ha, HAlign::Aligned | HAlign::Fit) { VAlign::Baseline } else { va }), "{name}");
    }
}

/// A TEXT is mirrored by its own flags, not its style's (#3679), so a Backwards or Upside-down
/// TEXT in a plain style stays drawn where it is.
#[test]
fn justifytext_keeps_mirrored_text_in_a_plain_style_where_it_is() {
    for (backwards, upside_down) in [(true, false), (false, true), (true, true)] {
        let (mut s, h) = session_with_text(json!({"at": [10, 5], "text": "Mirror", "height": 2.5, "rotation": 15}));
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Text(t) = &mut e.kind {
                    t.backwards = backwards;
                    t.upside_down = upside_down;
                }
            })
            .unwrap();
        let before = ink(s.doc().unwrap(), &text_of(&s, h));
        for name in ["Right", "TC", "MR", "BL"] {
            s.execute("justifytext", &json!({"handles": [h.hex()], "justify": name})).unwrap();
            same(&before, &ink(s.doc().unwrap(), &text_of(&s, h)), &format!("{name} backwards={backwards} upside_down={upside_down}"));
        }
    }
}

#[test]
fn justifytext_moves_the_alignment_point_not_the_text() {
    let (mut s, h) = session_with_text(json!({"at": [10, 5], "text": "ABCD", "height": 2}));
    let w = {
        let t = text_of(&s, h);
        cadcraft_render::place_text_entity(s.doc().unwrap(), &t, &t.value).0.width
    };
    let r = s.execute("justifytext", &json!({"handles": [h.hex()], "justify": "TR"})).unwrap();
    assert_eq!(r["changed"], 1);
    let t = text_of(&s, h);
    assert_eq!((t.halign, t.valign), (HAlign::Right, VAlign::Top));
    // Top right: the end of the baseline, a height above it.
    let at = t.justify_point();
    assert!((at.x - (10.0 + w)).abs() < 1e-9 && (at.y - 7.0).abs() < 1e-9, "{at:?}");
}

#[test]
fn justifytext_leaves_fit_text_drawn_as_it_was() {
    let (mut s, h) = session_with_text(json!({"at": [0, 0], "text": "Fit me", "height": 2, "justify": "F"}));
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.align_pt = Some(cadcraft_geom::Vec3::new(30.0, 40.0, 0.0));
            }
        })
        .unwrap();
    let before = ink(s.doc().unwrap(), &text_of(&s, h));
    for name in ["MC", "Align", "BR", "Fit"] {
        s.execute("justifytext", &json!({"handles": [h.hex()], "justify": name})).unwrap();
        same(&before, &ink(s.doc().unwrap(), &text_of(&s, h)), name);
    }
}

/// A session with a TEXT "71" in an SHX font whose glyphs keep space on both sides of their ink
/// (compiled from shape source written for the test).
fn session_with_shx_text(font: &str, p: Value) -> (Session, Handle) {
    let src = "*0,4,cadcraft bearing test\n21,7,0,0\n*49,16,c49\n2,8,(6,0),1,8,(0,21),8,(5,0),2,8,(9,-21),0\n\
               *55,16,c55\n2,8,(3,21),1,8,(14,0),8,(-10,-21),2,8,(13,0),0\n";
    session_with_text_in(font, src, false, p)
}

/// A session with a TEXT in the SHX font compiled from `src`, set `vertical` or not.
fn session_with_text_in(font: &str, src: &str, vertical: bool, p: Value) -> (Session, Handle) {
    cadcraft_fonts::shx::register(font, &cadcraft_fonts::shx::compile(src).unwrap()).unwrap();
    let (mut s, h) = session_with_text(p);
    let mut style = s.doc().unwrap().text_style("Standard").cloned().unwrap();
    style.name = "Shx".into();
    style.font = font.into();
    style.vertical = vertical;
    s.doc_mut().unwrap().text_styles.push(style);
    s.execute("properties.set", &json!({"handles": [h.hex()], "style": "Shx"})).unwrap();
    (s, h)
}

#[test]
fn justifytext_keeps_shx_text_drawn_where_it_is_to_and_from_fit_and_align() {
    for oblique in [0, 20] {
        let (mut s, h) = session_with_shx_text("cadcraft-engine-justify.shx", json!({"at": [10, 5], "text": "71", "height": 21, "rotation": 30}));
        s.execute("properties.set", &json!({"handles": [h.hex()], "oblique": oblique})).unwrap();
        let start = ink(s.doc().unwrap(), &text_of(&s, h));
        for name in ["Fit", "Left", "Align", "MC", "Fit", "Align", "Right"] {
            s.execute("justifytext", &json!({"handles": [h.hex()], "justify": name})).unwrap();
            same(&start, &ink(s.doc().unwrap(), &text_of(&s, h)), &format!("{name}, oblique {oblique}"));
        }
        // Stretched between its points: the other justifications keep the stretched line.
        for (two, one) in [("Fit", "Left"), ("Align", "Right")] {
            s.execute("justifytext", &json!({"handles": [h.hex()], "justify": two})).unwrap();
            s.execute("properties.set", &json!({"handles": [h.hex()], "alignmentX": 110, "alignmentY": 5})).unwrap();
            let stretched = ink(s.doc().unwrap(), &text_of(&s, h));
            s.execute("justifytext", &json!({"handles": [h.hex()], "justify": one})).unwrap();
            same(&stretched, &ink(s.doc().unwrap(), &text_of(&s, h)), &format!("{two} to {one}, oblique {oblique}"));
        }
    }
}

/// Vertical SHX text is measured with its lean between the points of Align and Fit: as it is drawn
/// between them, and where JUSTIFYTEXT and Properties put the second one.
#[test]
fn obliqued_vertical_shx_text_reaches_the_second_point_of_fit_and_align() {
    // "A" leans over its top right corner, the furthest it reaches.
    let src = "*0,4,cadcraft vertical test\n6,2,2,0\n*65,7,UCA\n1,064,040,06C,2,020,0\n";
    let reach = |s: &Session, h| ink(s.doc().unwrap(), &text_of(s, h)).iter().fold(f64::MIN, |x, q| x.max(q.x));
    let (mut s, h) = session_with_text_in("cadcraft-engine-vertical.shx", src, true, json!({"at": [10, 5], "text": "A", "height": 6}));
    s.execute("properties.set", &json!({"handles": [h.hex()], "oblique": 45})).unwrap();
    let before = ink(s.doc().unwrap(), &text_of(&s, h));
    // 4 wide, and 6 more over its height.
    assert!((reach(&s, h) - 20.0).abs() < 1e-9, "{}", reach(&s, h));
    for command in ["justifytext", "properties.set"] {
        for name in ["Fit", "Align"] {
            s.execute(command, &json!({"handles": [h.hex()], "justify": name})).unwrap();
            let end = text_of(&s, h).align_pt.unwrap();
            assert!((end.x - 20.0).abs() < 1e-9 && (end.y - 5.0).abs() < 1e-9, "{command} {name}: {end:?}");
            same(&before, &ink(s.doc().unwrap(), &text_of(&s, h)), &format!("{command} {name}"));
            s.execute(command, &json!({"handles": [h.hex()], "justify": "Left"})).unwrap();
        }
    }
    // Drawn between other points: the ink still ends on the second.
    s.execute("justifytext", &json!({"handles": [h.hex()], "justify": "Align"})).unwrap();
    s.execute("properties.set", &json!({"handles": [h.hex()], "alignmentX": 30, "alignmentY": 5})).unwrap();
    assert!((reach(&s, h) - 30.0).abs() < 1e-9, "{}", reach(&s, h));
}

/// Fit and Align without a second point (Justify in Properties, ATTDEF) put it where the text ends,
/// so the text keeps its size.
#[test]
fn fit_and_align_without_a_second_point_keep_the_size_of_shx_text() {
    let (mut s, h) = session_with_shx_text("cadcraft-engine-fit.shx", json!({"at": [10, 5], "text": "71", "height": 21}));
    let before = ink(s.doc().unwrap(), &text_of(&s, h));
    for name in ["Fit", "Align"] {
        s.execute("properties.set", &json!({"handles": [h.hex()], "justify": "Left"})).unwrap();
        s.execute("properties.set", &json!({"handles": [h.hex()], "justify": name})).unwrap();
        same(&before, &ink(s.doc().unwrap(), &text_of(&s, h)), name);
    }
    // So does an attribute definition made aligned or fit with one point: it draws its tag.
    for name in ["Fit", "Align"] {
        let a = handle(&s.execute("attdef", &json!({"tag": "71", "at": [10, 5], "height": 21, "style": "Shx", "justify": name})).unwrap());
        let tag = Text { value: "71".into(), ..text_of(&s, a) };
        same(&before, &ink(s.doc().unwrap(), &tag), &format!("a definition, {name}"));
    }
}

#[test]
fn justifytext_keeps_mtext_where_it_is() {
    let mut s = Session::new();
    let h = handle(&s.execute("mtext", &json!({"at": [4, 9], "text": "Single line note", "height": 2, "rotation": 40})).unwrap());
    let before = mink(s.doc().unwrap(), &mtext_of(&s, h));
    for (name, attach) in [
        ("BR", 9),
        ("MC", 5),
        ("TL", 1),
        ("TR", 3),
        ("BL", 7),
        ("Middle", 5),
        ("Center", 8),
        ("Right", 9),
        ("Left", 7),
        ("TC", 2),
        ("Align", 7),
        ("ML", 4),
        ("Fit", 7),
    ] {
        s.execute("justifytext", &json!({"handles": [h.hex()], "justify": name})).unwrap();
        let m = mtext_of(&s, h);
        assert_eq!(m.attach, attach, "{name}");
        same(&before, &mink(s.doc().unwrap(), &m), name);
    }
}

#[test]
fn justifytext_keeps_wrapped_mtext_lines_where_they_are() {
    let mut s = Session::new();
    let h = handle(&s.execute("mtext", &json!({"at": [0, 0], "text": "one two three four five six seven", "height": 1, "width": 12})).unwrap());
    let before = mink(s.doc().unwrap(), &mtext_of(&s, h));
    // The lines stay left aligned in the left column: nothing but the attachment point changes.
    for name in ["BL", "ML", "TL"] {
        s.execute("justifytext", &json!({"handles": [h.hex()], "justify": name})).unwrap();
        same(&before, &mink(s.doc().unwrap(), &mtext_of(&s, h)), name);
    }
}

/// The block of MTEXT in columns is all its columns and gutters, not one column.
#[test]
fn justifytext_keeps_mtext_in_columns_where_it_is() {
    use cadcraft_doc::{MTextColumnType, MTextColumns};
    let columns = |kind| MTextColumns { kind, count: 2, gutter: 2.0, height: 4.0, auto_height: true, ..MTextColumns::default() };
    for kind in [MTextColumnType::Static, MTextColumnType::Dynamic] {
        let mut s = Session::new();
        // Left-aligned paragraphs, so the lines don't follow the attachment point within a column.
        let text = "\\pql;one two three four five six seven eight nine ten";
        let h = handle(&s.execute("mtext", &json!({"at": [3, 5], "text": text, "height": 1, "width": 10, "rotation": 30})).unwrap());
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let cadcraft_doc::EntityKind::MText(m) = &mut e.kind {
                    m.columns = Some(columns(kind));
                }
            })
            .unwrap();
        let before = mink(s.doc().unwrap(), &mtext_of(&s, h));
        let m = mtext_of(&s, h);
        let probe = MText { rotation: 0.0, ..m.clone() };
        let block = cadcraft_render::layout_mtext_entity(s.doc().unwrap(), &probe).bounds;
        assert!(block.width() > 1.5 * m.width, "{kind:?}: the text runs into a second column");
        for name in ["TC", "BR", "MC", "TL"] {
            s.execute("justifytext", &json!({"handles": [h.hex()], "justify": name})).unwrap();
            same(&before, &mink(s.doc().unwrap(), &mtext_of(&s, h)), &format!("{kind:?} {name}"));
        }
    }
}

#[test]
fn justifytext_skips_what_it_cannot_justify_and_counts_it() {
    let mut s = Session::new();
    let m = handle(&s.execute("mtext", &json!({"at": [0, 0], "text": "M", "height": 1})).unwrap());
    let line = handle(&s.execute("line", &json!({"points": [[0, 0], [1, 1]]})).unwrap());
    // Fit is bottom left for MTEXT, as in AutoCAD; the line is not text.
    let r = s.execute("justifytext", &json!({"handles": [m.hex(), line.hex()], "justify": "Fit"})).unwrap();
    assert_eq!((r["changed"].clone(), r["ignored"].clone()), (json!(1), json!(1)));
    assert_eq!(mtext_of(&s, m).attach, 7);
    // Existing leaves the justification as it is.
    let r = s.execute("justifytext", &json!({"handles": [m.hex()], "justify": "Existing"})).unwrap();
    assert_eq!(r["changed"], 0);
    assert_eq!(mtext_of(&s, m).attach, 7);
    assert!(s.execute("justifytext", &json!({"handles": [m.hex()], "justify": "Sideways"})).is_err());
    assert!(s.execute("justifytext", &json!({"handles": [m.hex()]})).is_err());
}

#[test]
fn justifytext_leaves_locked_layers_alone() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({"name": "L", "current": true})).unwrap();
    let h = handle(&s.execute("text", &json!({"at": [0, 0], "text": "Locked", "height": 1})).unwrap());
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    assert!(s.doc().unwrap().layer("L").unwrap().locked);
    let before = text_of(&s, h);
    let r = s.execute("justifytext", &json!({"handles": [h.hex()], "justify": "MC"})).unwrap();
    assert_eq!((r["changed"].clone(), r["locked"].clone()), (json!(0), json!(1)));
    assert_eq!(text_of(&s, h), before);
}

#[test]
fn justifytext_changes_attribute_definitions_and_block_attributes() {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "ADAPTER 01", "at": [0, 15], "height": 3})).unwrap();
    let def = s.doc().unwrap().model.last().unwrap().handle;
    let before_def = ink(s.doc().unwrap(), &text_of(&s, def));
    s.execute("justifytext", &json!({"handles": [def.hex()], "justify": "MC"})).unwrap();
    let t = text_of(&s, def);
    assert_eq!((t.halign, t.valign), (HAlign::Center, VAlign::Middle));
    same(&before_def, &ink(s.doc().unwrap(), &t), "attdef");

    let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "Eq", "handles": handles, "base": [0, 0], "keep": "delete"})).unwrap();
    let ins = handle(&s.execute("insert", &json!({"name": "Eq", "at": [100, 200], "scale": 2, "rotation": 30})).unwrap());
    let attrib = |s: &Session| match &s.doc().unwrap().entity(ins).unwrap().kind {
        EntityKind::Insert(i) => i.attribs[0].text.clone(),
        k => panic!("{k:?}"),
    };
    let before = ink(s.doc().unwrap(), &attrib(&s));
    let r = s.execute("justifytext", &json!({"handles": [ins.hex()], "justify": "BR"})).unwrap();
    assert_eq!(r["changed"], 1);
    let t = attrib(&s);
    assert_eq!((t.halign, t.valign), (HAlign::Right, VAlign::Bottom));
    same(&before, &ink(s.doc().unwrap(), &t), "attribute");
}

/// A multiline attribute, and a block reference with no attributes, are counted as not changed,
/// so the tally accounts for every object and attribute it was given.
#[test]
fn justifytext_counts_what_a_block_reference_leaves_unchanged() {
    let mut s = Session::new();
    let mh = handle(&s.execute("mtext", &json!({"at": [0, 0], "text": "M", "height": 1})).unwrap());
    let m = mtext_of(&s, mh);
    s.execute("attdef", &json!({"tag": "T", "default": "ONE", "at": [0, 15], "height": 3})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [1, 1]]})).unwrap();
    let handles: Vec<_> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "Eq", "handles": handles, "base": [0, 0], "keep": "delete"})).unwrap();
    let ins = handle(&s.execute("insert", &json!({"name": "Eq", "at": [100, 200]})).unwrap());
    s.doc_mut()
        .unwrap()
        .modify_entity(ins, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                let mut two = i.attribs[0].clone();
                two.multiline = Some(cadcraft_doc::MultilineAttrib { mtext: m, read_as: "M".into() });
                i.attribs.push(two);
            }
        })
        .unwrap();
    let r = s.execute("justifytext", &json!({"handles": [ins.hex()], "justify": "MC"})).unwrap();
    assert_eq!((r["changed"].clone(), r["ignored"].clone()), (json!(1), json!(1)), "{r}");

    let line = handle(&s.execute("line", &json!({"points": [[0, 0], [2, 2]]})).unwrap());
    s.execute("block", &json!({"name": "Bare", "handles": [line.hex()], "base": [0, 0], "keep": "delete"})).unwrap();
    let bare = handle(&s.execute("insert", &json!({"name": "Bare", "at": [0, 0]})).unwrap());
    let r = s.execute("justifytext", &json!({"handles": [bare.hex()], "justify": "MC"})).unwrap();
    assert_eq!((r["changed"].clone(), r["ignored"].clone()), (json!(0), json!(1)), "{r}");
}

#[test]
fn justifytext_at_the_command_line_is_one_undo_step() {
    let (mut s, h) = session_with_text(json!({"at": [10, 5], "text": "Line", "height": 2}));
    let before = text_of(&s, h);
    s.set_selection(vec![h]);
    s.script("JUSTIFYTEXT\nMC\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!((text_of(&s, h).halign, text_of(&s, h).valign), (HAlign::Center, VAlign::Middle));
    s.undo().unwrap();
    assert_eq!(text_of(&s, h), before);
}

// ---------------- SCALETEXT ----------------

fn about(p: Vec2, base: Vec2, k: f64) -> Vec2 {
    base + (p - base) * k
}

#[test]
fn scaletext_existing_scales_about_the_alignment_point() {
    let (mut s, h) = session_with_text(json!({"at": [10, 5], "text": "ABCD", "height": 2, "justify": "MC"}));
    let before = ink(s.doc().unwrap(), &text_of(&s, h));
    s.execute("scaletext", &json!({"handles": [h.hex()], "height": 6})).unwrap();
    let t = text_of(&s, h);
    assert_eq!((t.height, t.insert.x, t.insert.y), (6.0, 10.0, 5.0));
    let want: Vec<_> = before.iter().map(|p| about(*p, Vec2::new(10.0, 5.0), 3.0)).collect();
    same(&want, &ink(s.doc().unwrap(), &t), "existing");
}

#[test]
fn scaletext_named_base_point_stays_put() {
    let (mut s, h) = session_with_text(json!({"at": [10, 5], "text": "ABCD", "height": 2}));
    let t0 = text_of(&s, h);
    let before = ink(s.doc().unwrap(), &t0);
    let w = cadcraft_render::place_text_entity(s.doc().unwrap(), &t0, &t0.value).0.width;
    let centre = Vec2::new(10.0 + w / 2.0, 5.0);
    let r = s.execute("scaletext", &json!({"handles": [h.hex()], "base": "Center", "factor": 2.5})).unwrap();
    assert_eq!(r["changed"], 1);
    let t = text_of(&s, h);
    assert_eq!((t.height, t.halign, t.valign), (5.0, HAlign::Left, VAlign::Baseline), "justification kept");
    let want: Vec<_> = before.iter().map(|p| about(*p, centre, 2.5)).collect();
    same(&want, &ink(s.doc().unwrap(), &t), "centre");
    s.undo().unwrap();
    assert_eq!(text_of(&s, h), t0);
}

#[test]
fn scaletext_match_object_takes_the_height_of_the_picked_text() {
    let mut s = Session::new();
    let a = handle(&s.execute("text", &json!({"at": [0, 0], "text": "A", "height": 1})).unwrap());
    let b = handle(&s.execute("text", &json!({"at": [0, 10], "text": "B", "height": 4})).unwrap());
    let m = handle(&s.execute("mtext", &json!({"at": [0, 20], "text": "C", "height": 0.5})).unwrap());
    s.execute("scaletext", &json!({"handles": [a.hex(), m.hex()], "match": b.hex()})).unwrap();
    assert_eq!(text_of(&s, a).height, 4.0);
    assert_eq!(mtext_of(&s, m).height, 4.0);
    assert_eq!(text_of(&s, b).height, 4.0);
    let line = handle(&s.execute("line", &json!({"points": [[0, 0], [1, 1]]})).unwrap());
    assert!(s.execute("scaletext", &json!({"handles": [a.hex()], "match": line.hex()})).is_err());
}

#[test]
fn scaletext_scales_mtext_about_its_attachment_point_and_keeps_its_wrapping() {
    let mut s = Session::new();
    let h = handle(&s.execute("mtext", &json!({"at": [5, 5], "text": "one two three four", "height": 1, "width": 6})).unwrap());
    let before = mink(s.doc().unwrap(), &mtext_of(&s, h));
    s.execute("scaletext", &json!({"handles": [h.hex()], "base": "TL", "factor": 2})).unwrap();
    let m = mtext_of(&s, h);
    assert_eq!((m.height, m.width, m.insert.x, m.insert.y), (2.0, 12.0, 5.0, 5.0));
    let want: Vec<_> = before.iter().map(|p| about(*p, Vec2::new(5.0, 5.0), 2.0)).collect();
    same(&want, &mink(s.doc().unwrap(), &m), "mtext");
    // About the bottom left corner instead: the corner stays, the insertion point moves up.
    s.execute("scaletext", &json!({"handles": [h.hex()], "base": "BL", "factor": 0.5})).unwrap();
    let m2 = mtext_of(&s, h);
    assert_eq!((m2.height, m2.width), (1.0, 6.0));
    assert!(m2.insert.y < 5.0 && m2.insert.x == 5.0, "{:?}", m2.insert);
}

#[test]
fn scaletext_checks_its_arguments() {
    let (mut s, h) = session_with_text(json!({"at": [0, 0], "text": "A", "height": 1}));
    let hs = json!([h.hex()]);
    assert!(s.execute("scaletext", &json!({"handles": hs})).is_err(), "no size");
    assert!(s.execute("scaletext", &json!({"handles": hs, "height": 2, "factor": 2})).is_err(), "two sizes");
    assert!(s.execute("scaletext", &json!({"handles": hs, "height": 0})).is_err());
    assert!(s.execute("scaletext", &json!({"handles": hs, "factor": -1})).is_err());
    assert!(s.execute("scaletext", &json!({"handles": hs, "height": 2, "base": "Fit"})).is_err());
    assert!(s.execute("scaletext", &json!({"handles": hs, "height": 2, "base": "Nowhere"})).is_err());
    assert_eq!(text_of(&s, h).height, 1.0);
}

#[test]
fn scaletext_at_the_command_line_asks_base_then_height() {
    let (mut s, h) = session_with_text(json!({"at": [10, 5], "text": "ABCD", "height": 2}));
    s.set_selection(vec![h]);
    s.script("SCALETEXT\nExisting\n3\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(text_of(&s, h).height, 3.0);
    s.set_selection(vec![h]);
    s.script("SCALETEXT\nExisting\nScale factor\n2\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(text_of(&s, h).height, 6.0);
}

#[test]
fn justifytext_keeps_vni_legacy_text_stationary() {
    // Why: Both frame() and text_anchor() in text_justify.rs must measure the transcoded VNI string so JUSTIFYTEXT does not shift drawn glyphs.
    let mut s = Session::new();
    s.execute("style", &json!({ "name": "Vni", "font": "VNI-Times", "current": true })).unwrap();
    let h = handle(&s.execute("text", &json!({ "at": [10, 5], "text": "Baûn veõ", "height": 2.5 })).unwrap());
    let drawn_pts = |doc: &Drawing, t: &Text| -> Vec<Vec2> {
        let (sh, _) = cadcraft_render::place_text_entity(doc, t, &t.value);
        sh.strokes.into_iter().chain(sh.glyphs.into_iter().flatten()).flatten().collect()
    };
    let before = drawn_pts(s.doc().unwrap(), &text_of(&s, h));

    for name in ["Right", "MC", "Center", "Fit", "Left"] {
        s.execute("justifytext", &json!({"handles": [h.hex()], "justify": name})).unwrap();
        same(&before, &drawn_pts(s.doc().unwrap(), &text_of(&s, h)), name);
    }
}
