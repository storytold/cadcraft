//! Annotative text inside a block definition survives a save: its `AcadAnnotative` xdata and its
//! annotation scale contexts are written back, and follow the text when it was edited. CADCraft
//! has no annotative text there of its own, and without them AutoCAD shows it at every scale.
//!
//! The fixture is synthetic: block LABEL holds an MTEXT, a right-justified TEXT and an ATTDEF,
//! each annotative at 1:2 (default) and 1:10, and a reference to it has an annotative ATTRIB.

use cadcraft_doc::geom::{Mat3, Vec2};
use cadcraft_doc::{Drawing, EntityKind, Handle};
use cadcraft_io::read_dxf;

const MTEXT: &str = "40";
const RIGHT: &str = "50";
const ATTDEF: &str = "60";
const ATTRIB: &str = "90";

const MARK: &str = "1001 AcadAnnotative|1000 AnnotativeData|1002 {|1070 1|1070 1|1002 }|";

/// The head of an entity with handle `h` whose extension dictionary is `h` + 1.
fn entity(kind: &str, h: u32, owner: &str) -> String {
    format!("0 {kind}|5 {h}|102 {{ACAD_XDICTIONARY|360 {}|102 }}|330 {owner}|100 AcDbEntity|8 0|", h + 1)
}

/// The extension dictionary, context manager, dictionary of contexts and two contexts (1:2, the
/// default, and 1:10) of the entity with handle `h`.
fn contexts(h: u32, class: &str, at_2: &str, at_10: &str) -> String {
    let dict = |n: u32, entries: String| format!("0 DICTIONARY|5 {}|330 {}|100 AcDbDictionary|281 1|{entries}", h + n, h + n - 1);
    let context = |n: u32, default: u8, scale: &str, own: &str| {
        let head = format!("0 ACDB_{class}OBJECTCONTEXTDATA_CLASS|5 {}|330 {}|100 AcDbObjectContextData|70 4|290 {default}|", h + n, h + 3);
        format!("{head}100 AcDbAnnotScaleObjectContextData|340 {scale}|{own}|")
    };
    [
        dict(1, format!("3 AcDbContextDataManager|360 {}|", h + 2)),
        dict(2, format!("3 ACDB_ANNOTATIONSCALES|350 {}|", h + 3)),
        dict(3, format!("3 *A1|350 {}|3 *A2|350 {}|", h + 4, h + 5)),
        context(4, 1, "12", at_2),
        context(5, 0, "13", at_10),
    ]
    .concat()
}

fn fixture() -> String {
    let scale = |h: u32, name: &str, units: u32| format!("0 SCALE|5 {h}|330 10|100 AcDbScale|70 0|300 {name}|140 1|141 {units}|290 0|");
    let src = [
        "0 SECTION|2 HEADER|9 $ACADVER|1 AC1032|0 ENDSEC|0 SECTION|2 TABLES|0 TABLE|2 BLOCK_RECORD|5 1|330 0|100 AcDbSymbolTable|70 1|",
        "0 BLOCK_RECORD|5 1F|330 1|100 AcDbSymbolTableRecord|100 AcDbBlockTableRecord|2 LABEL|0 ENDTAB|0 ENDSEC|0 SECTION|2 BLOCKS|",
        "0 BLOCK|5 20|330 1F|100 AcDbEntity|8 0|100 AcDbBlockBegin|2 LABEL|70 2|10 0|20 0|30 0|3 LABEL|1 |",
        &entity("MTEXT", 40, "1F"),
        "100 AcDbMText|10 0|20 10|30 0|40 2.5|41 20|71 1|72 5|1 Multi|",
        MARK,
        &entity("TEXT", 50, "1F"),
        "100 AcDbText|10 16|20 0|30 0|40 2.5|1 RIGHT|72 2|11 30|21 0|31 0|100 AcDbText|",
        MARK,
        &entity("ATTDEF", 60, "1F"),
        "100 AcDbText|10 5|20 5|30 0|40 2.5|1 X|100 AcDbAttributeDefinition|3 Tag?|2 TAG|70 0|",
        MARK,
        "0 ENDBLK|5 22|330 1F|100 AcDbEntity|8 0|100 AcDbBlockEnd|0 ENDSEC|0 SECTION|2 ENTITIES|",
        "0 INSERT|5 80|330 1E|100 AcDbEntity|8 0|100 AcDbBlockReference|66 1|2 LABEL|10 100|20 0|30 0|",
        &entity("ATTRIB", 90, "80"),
        "100 AcDbText|10 105|20 5|30 0|40 2.5|1 X|100 AcDbAttribute|2 TAG|70 0|",
        MARK,
        "0 SEQEND|5 99|330 80|100 AcDbEntity|8 0|0 ENDSEC|0 SECTION|2 OBJECTS|",
        "0 DICTIONARY|5 C|330 0|100 AcDbDictionary|281 1|3 ACAD_SCALELIST|350 10|",
        "0 DICTIONARY|5 10|330 C|100 AcDbDictionary|281 1|3 A0|350 11|3 A1|350 12|3 A2|350 13|",
        &scale(11, "1:1", 1),
        &scale(12, "1:2", 2),
        &scale(13, "1:10", 10),
        // At 1:10 the MText is somewhere else, and wider than its scale makes it.
        &contexts(
            40,
            "MTEXT",
            "70 1|10 1|20 0|30 0|11 0|21 10|31 0|40 20|41 0|42 8.75|43 2.5|71 0",
            "70 1|10 1|20 0|30 0|11 3|21 14|31 0|40 130|41 0|42 43.75|43 12.5|71 0",
        ),
        &contexts(50, "TEXT", "70 2|50 0|10 16|20 0|11 30|21 0", "70 2|50 0|10 -40|20 0|11 30|21 0"),
        &contexts(60, "MTEXTATTRIBUTE", "70 0|50 0|10 5|20 5|11 5|21 5|290 0", "70 0|50 0|10 6|20 7|11 6|21 7|290 0"),
        &contexts(90, "MTEXTATTRIBUTE", "70 0|50 0|10 105|20 5|11 105|21 5|290 0", "70 0|50 0|10 106|20 7|11 106|21 7|290 0"),
        "0 ENDSEC|0 EOF|",
    ]
    .concat();
    src.split_terminator('|')
        .map(|l| {
            let (code, value) = l.split_once(' ').unwrap_or((l, ""));
            format!("{code}\n{value}\n")
        })
        .collect()
}

type Groups = Vec<(i32, String)>;

fn get(tags: &[(i32, String)], code: i32) -> Option<&str> {
    tags.iter().find(|(c, _)| *c == code).map(|(_, v)| v.as_str())
}

fn num(tags: &[(i32, String)], code: i32) -> f64 {
    get(tags, code).and_then(|v| v.parse().ok()).unwrap_or(f64::NAN)
}

fn at(tags: &[(i32, String)], code: i32) -> Vec2 {
    Vec2::new(num(tags, code), num(tags, code + 10))
}

/// Whether the entity with handle `h` in `text` is marked annotative, and its contexts: (scale,
/// default, the groups after the scale). An attribute, whose handle is new, is the only ATTRIB.
fn written(text: &str, h: &str) -> (bool, Vec<(String, bool, Groups)>) {
    let mut recs: Vec<(String, Groups)> = Vec::new();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    for pair in lines.as_chunks::<2>().0 {
        match pair[0].parse::<i32>().unwrap() {
            0 => recs.push((pair[1].into(), Vec::new())),
            code => recs.last_mut().unwrap().1.push((code, pair[1].into())),
        }
    }
    let find = |h: &str| recs.iter().find(|(_, t)| get(t, 5) == Some(h)).map(|(_, t)| t);
    let attrib = || recs.iter().find(|(k, _)| k == "ATTRIB").map(|(_, t)| t);
    let e = if h == ATTRIB { attrib() } else { find(h) }.unwrap();
    let marks = e.iter().filter(|(c, v)| *c == 1001 && v == "AcadAnnotative").count();
    assert!(marks <= 1, "marked once");
    let entry = |t: &Groups, key: &str| t.iter().position(|(c, v)| *c == 3 && v == key).and_then(|i| find(&t[i + 1].1));
    let dict = get(e, 360)
        .and_then(find)
        .and_then(|x| entry(x, "AcDbContextDataManager"))
        .and_then(|m| entry(m, "ACDB_ANNOTATIONSCALES"))
        .cloned()
        .unwrap_or_default();
    let list = dict.iter().filter(|(c, _)| *c == 350).map(|(_, h)| {
        let t = find(h).unwrap();
        let after = t.iter().position(|(c, _)| *c == 340).unwrap();
        let scale = find(&t[after].1).and_then(|s| get(s, 300)).unwrap();
        // `1` and `1.0` are the same.
        let value = |v: &String| v.parse::<f64>().map_or(v.clone(), |x| x.to_string());
        (scale.to_string(), get(t, 290) == Some("1"), t[after + 1..].iter().map(|(c, v)| (*c, value(v))).collect())
    });
    (marks == 1, list.collect())
}

/// The groups after the scale of both contexts of `h`, which is still annotative at 1:2 (default)
/// and 1:10.
fn both(text: &str, h: &str) -> [Groups; 2] {
    let (marked, contexts) = written(text, h);
    assert!(marked && contexts.iter().map(|c| (c.0.as_str(), c.1)).eq([("1:2", true), ("1:10", false)]), "{h}: {contexts:?}");
    <[_; 2]>::try_from(contexts).unwrap().map(|c| c.2)
}

fn read() -> Drawing {
    read_dxf(fixture().as_bytes()).unwrap()
}

fn save(d: &Drawing) -> String {
    String::from_utf8(cadcraft_io::write(d, "x.dxf").unwrap()).unwrap()
}

/// The fixture with `edit` made to the block's object `h`, saved.
fn edited(h: &str, edit: impl FnOnce(&mut EntityKind)) -> String {
    edited_in(read(), h, edit)
}

fn edited_in(mut d: Drawing, h: &str, edit: impl FnOnce(&mut EntityKind)) -> String {
    let b = std::sync::Arc::make_mut(d.blocks.values_mut().find(|b| b.name == "LABEL").unwrap());
    assert!(b.entities.modify(Handle::parse_hex(h).unwrap(), |e| edit(&mut e.kind)));
    save(&d)
}

fn close(a: Vec2, b: Vec2) {
    assert!(a.dist(b) < 1e-6, "{a:?} vs {b:?}");
}

#[test]
fn annotative_text_in_a_block_keeps_its_contexts() {
    let source = fixture();
    let once = save(&read());
    let twice = save(&read_dxf(once.as_bytes()).unwrap());
    for h in [MTEXT, RIGHT, ATTDEF, ATTRIB] {
        let (marked, contexts) = written(&source, h);
        assert!(marked && contexts.len() == 2);
        assert_eq!(written(&once, h), (marked, contexts), "{h}");
        assert_eq!(written(&twice, h), written(&once, h), "{h} saved again");
    }
}

#[test]
fn contexts_follow_a_text_moved_and_turned_in_its_block() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let turn = Mat3::translate(Vec2::new(100.0, 0.0)).then_before(Mat3::rotate(quarter));
    let (was, now) = (both(&fixture(), MTEXT), both(&edited(MTEXT, |k| k.transform(&turn)), MTEXT));
    for (was, now) in was.iter().zip(&now) {
        close(at(now, 11), turn.apply(at(was, 11)));
        close(at(now, 10), Vec2::Y);
        // The rest is its own at that scale.
        for code in [70, 40, 42, 43] {
            assert_eq!(num(now, code), num(was, code), "{code}");
        }
    }
    let (was, now) = (both(&fixture(), ATTDEF), both(&edited(ATTDEF, |k| k.transform(&turn)), ATTDEF));
    for (was, now) in was.iter().zip(&now) {
        close(at(now, 10), turn.apply(at(was, 10)));
        assert!((num(now, 50) - 90.0).abs() < 1e-6);
        assert_eq!(now.last(), was.last(), "what follows the text's groups");
    }
}

#[test]
fn contexts_follow_a_text_resized_in_its_block() {
    // The start of a right-justified text is as far again from its alignment point.
    let start = |text: &str| both(text, RIGHT).map(|t| at(&t, 11) - at(&t, 10));
    let text = edited(RIGHT, |k| k.transform(&Mat3::scale(2.0, 2.0)));
    for (was, now) in start(&fixture()).into_iter().zip(start(&text)) {
        close(now, was * 2.0);
    }
    let widths = |text: &str| both(text, MTEXT).map(|t| num(&t, 40));
    let text = edited(MTEXT, |k| {
        if let EntityKind::MText(t) = k {
            t.width *= 3.0
        }
    });
    assert_eq!(widths(&text), widths(&fixture()).map(|w| w * 3.0));
}

/// The Block Editor takes a block's objects to its base point and back, REFEDIT to the reference.
#[test]
fn contexts_of_a_text_taken_away_and_back_stay_as_read() {
    let away = Mat3::translate(Vec2::new(500_000.1, 300_000.7)).then_before(Mat3::rotate(0.7)).then_before(Mat3::scale(3.0, 3.0));
    let back = away.inverse().unwrap();
    for h in [MTEXT, RIGHT, ATTDEF] {
        let text = edited(h, |k| {
            k.transform(&away);
            k.transform(&back);
        });
        assert_eq!(written(&text, h), written(&fixture(), h), "{h}");
    }
}

/// How far the start of [`RIGHT`] is left of its alignment point in each context.
fn widths(text: &str) -> [f64; 2] {
    both(text, RIGHT).map(|t| (at(&t, 11) - at(&t, 10)).x)
}

fn as_text(f: impl FnOnce(&mut cadcraft_doc::Text)) -> impl FnOnce(&mut EntityKind) {
    |k| {
        if let EntityKind::Text(t) = k {
            f(t)
        }
    }
}

#[test]
fn a_justified_text_s_start_fits_what_it_draws_at_every_scale() {
    let was = widths(&fixture());
    let change = |f: fn(&mut cadcraft_doc::Text)| {
        let text = edited(RIGHT, as_text(f));
        for t in &both(&text, RIGHT) {
            close(at(t, 11), Vec2::new(30.0, 0.0));
        }
        widths(&text)
    };
    let taller = change(|t| t.height *= 2.0);
    assert!(taller.iter().zip(&was).all(|(now, was)| (now - was * 2.0).abs() < 1e-6), "{taller:?} vs {was:?}");
    let short = change(|t| t.value = "R".into());
    let long = change(|t| t.value = "RIGHT RIGHT".into());
    assert!(short.iter().zip(&long).all(|(short, long)| 0.0 < *short && short < long), "{short:?} vs {long:?}");
    let sized = |at: [f64; 2]| assert!((at[1] - at[0] * 5.0).abs() < 1e-6, "sized for its scale: {at:?}");
    sized(long);
    // Mirrored text still reads from left to right.
    let mirrored = widths(&edited(RIGHT, |k| k.transform(&Mat3::scale(-1.0, 1.0))));
    assert!(mirrored.iter().zip(&was).all(|(now, was)| (now - was).abs() < 1e-6), "{mirrored:?} vs {was:?}");

    // A text without a height of its own has its style's.
    let unsized_text = fixture().replace("\n40\n2.5\n1\nRIGHT\n", "\n40\n0\n1\nRIGHT\n");
    assert_ne!(unsized_text, fixture());
    let d = read_dxf(unsized_text.as_bytes()).unwrap();
    let own = widths(&edited_in(d.clone(), RIGHT, as_text(|t| t.value = "RIGHT RIGHT".into())));
    assert!(own[0] > 1e-3);
    sized(own);
    // Given one, its start moves by how much taller it draws.
    let mut drawn = 0.0;
    let taller = widths(&edited_in(d.clone(), RIGHT, as_text(|t| (drawn, t.height) = (d.text_height(t), 5.0))));
    assert!(taller.iter().zip(&was).all(|(now, was)| (now - was * 5.0 / drawn).abs() < 1e-6), "{taller:?} vs {was:?} at {drawn}");

    // The style draws wider now, under the same name.
    let mut d = read();
    let mut style = d.text_style("Standard").cloned().unwrap_or_default();
    style.font = if style.font.to_ascii_lowercase().contains("mono") { "simplex.shx" } else { "monotxt.shx" }.into();
    d.text_styles.retain(|s| !s.name.eq_ignore_ascii_case("Standard"));
    d.text_styles.push(style);
    let restyled = widths(&save(&d));
    assert_ne!(restyled, was);
    sized(restyled);
}

#[test]
fn a_fit_text_s_baseline_keeps_its_length_at_every_scale() {
    let source = fixture().replace("\n72\n2\n", "\n72\n5\n").replace("\n70\n2\n50\n0\n", "\n70\n5\n50\n0\n");
    let was = both(&source, RIGHT).map(|t| at(&t, 11) - at(&t, 10));
    assert!(was[1].len() > was[0].len());
    let line = |m: Mat3| {
        let text = edited_in(read_dxf(source.as_bytes()).unwrap(), RIGHT, |k| k.transform(&m));
        both(&text, RIGHT).map(|t| at(&t, 11) - at(&t, 10))
    };
    let moved = line(Mat3::translate(Vec2::new(1.0, 2.0)));
    let quarter = std::f64::consts::FRAC_PI_2;
    let turned = line(Mat3::scale(2.0, 2.0).then_before(Mat3::rotate(quarter)));
    for i in 0..2 {
        close(moved[i], was[i]);
        close(turned[i], was[i].rotate(quarter) * 2.0);
    }
    // Scaled about its own start, which stays: at the other scale its start is elsewhere, and moves.
    let was = both(&source, RIGHT);
    let base = at(&was[0], 10);
    let about = Mat3::translate(base).then_before(Mat3::scale(2.0, 2.0)).then_before(Mat3::translate(-base));
    let text = edited_in(read_dxf(source.as_bytes()).unwrap(), RIGHT, |k| k.transform(&about));
    for (t, was) in both(&text, RIGHT).iter().zip(&was) {
        close(at(t, 10), about.apply(at(was, 10)));
        close(at(t, 11), about.apply(at(was, 11)));
    }
}

/// The baseline of fit text can end at 0,0: that is its second point, not a missing one.
#[test]
fn a_fit_text_ending_at_the_origin_keeps_its_length() {
    let source = fixture()
        .replace("\n72\n2\n", "\n72\n5\n")
        .replace("\n70\n2\n50\n0\n", "\n70\n5\n50\n0\n")
        .replace("\n10\n16\n20\n0\n", "\n10\n-14\n20\n0\n")
        .replace("\n10\n-40\n20\n0\n", "\n10\n-70\n20\n0\n")
        .replace("\n11\n30\n21\n0\n", "\n11\n0\n21\n0\n");
    let was = both(&source, RIGHT);
    assert!(was.iter().all(|t| at(t, 11) == Vec2::ZERO && at(t, 10) != Vec2::ZERO));
    let by = Vec2::new(1.0, 2.0);
    let text = edited_in(read_dxf(source.as_bytes()).unwrap(), RIGHT, |k| k.transform(&Mat3::translate(by)));
    for (t, was) in both(&text, RIGHT).iter().zip(&was) {
        close(at(t, 11), by);
        close(at(t, 10), at(was, 10) + by);
    }
}

/// BSAVEAS gives the objects of the new block handles of their own: each block's text has its own
/// contexts, which follow it alone.
#[test]
fn contexts_of_a_copied_text_follow_the_copy() {
    let mut d = read();
    let (from, to) = (Handle::parse_hex(RIGHT).unwrap(), d.new_handle());
    let by = Vec2::new(100.0, 0.0);
    let mut copy = (**d.block("LABEL").unwrap().entities.get(from).unwrap()).clone();
    copy.handle = to;
    copy.kind.transform(&Mat3::translate(by));
    let mut other = cadcraft_doc::Block::new("OTHER");
    other.entities.push(copy);
    d.blocks.insert("OTHER".into(), std::sync::Arc::new(other));
    let mut foreign = (*d.foreign).clone();
    foreign.keep_for_copies(&mut std::collections::BTreeMap::from([(from, to)]), || d.new_handle());
    d.foreign = std::sync::Arc::new(foreign);

    let text = save(&d);
    let was = both(&fixture(), RIGHT);
    for (h, by) in [(RIGHT, Vec2::ZERO), (&to.hex(), by)] {
        for (t, was) in both(&text, h).iter().zip(&was) {
            close(at(t, 11), at(was, 11) + by);
            close(at(t, 10), at(was, 10) + by);
        }
    }
}

/// The fixture's reference has no contexts of its own: it is at the same place at every scale.
#[test]
fn an_attribute_s_contexts_follow_a_reference_without_its_own() {
    let was = both(&fixture(), ATTRIB);
    let quarter = std::f64::consts::FRAC_PI_2;
    for m in [Mat3::translate(Vec2::new(50.0, 0.0)), Mat3::scale(2.0, 2.0), Mat3::rotate(quarter)] {
        let mut d = read();
        assert!(d.model.modify(Handle::parse_hex("80").unwrap(), |e| e.kind.transform(&m)));
        for (was, now) in was.iter().zip(&both(&save(&d), ATTRIB)) {
            close(at(now, 10), m.apply(at(was, 10)));
            close(at(now, 11), m.apply(at(was, 11)));
            close(Vec2::from_angle(num(now, 50).to_radians()), (m.apply(Vec2::X) - m.apply(Vec2::ZERO)).normalized());
        }
    }
}

#[test]
fn text_whose_default_scale_was_deleted_is_no_longer_annotative() {
    let without = |name: &str| {
        let mut d = read();
        d.scales.retain(|s| s.name != name);
        written(&save(&d), RIGHT)
    };
    let (marked, contexts) = without("1:10");
    assert!(marked && contexts.iter().map(|c| c.0.as_str()).eq(["1:2"]));
    // The text has its size at 1:2: AutoCAD would take it for the size at the scale that is left.
    assert_eq!(without("1:2"), (false, Vec::new()));
}

/// AutoCAD scales text marked annotative by its contexts, so a file without them has no mark.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_dwg_marks_text_annotative_only_with_its_contexts() {
    cadcraft_io::dwg_worker::allow_in_process();
    for version in [cadcraft_io::Version::R2000, cadcraft_io::Version::R2018] {
        let opts = cadcraft_io::SaveOptions { version: Some(version), ..Default::default() };
        let dwg = cadcraft_io::write_with(&read(), "x.dwg", &opts).unwrap();
        let text = save(&cadcraft_io::read(&dwg, "x.dwg").unwrap());
        for h in [MTEXT, RIGHT, ATTDEF, ATTRIB] {
            let (marked, contexts) = written(&text, h);
            assert!(!marked || !contexts.is_empty(), "{version:?} {h}");
        }
    }
}

#[test]
fn hostile_contexts_of_a_text_in_a_block_do_not_panic() {
    let source = fixture();
    let lines: Vec<&str> = source.lines().collect();
    for (code, from, to) in [
        ("11", "3", "1e999"),
        ("40", "130", "nan"),
        ("141", "10", "0"),
        ("340", "12", "40"),
        ("360", "42", "41"),
        ("41", "20", "0"),
        ("40", "2.5", "0"),
    ] {
        let (mut text, mut found) = (String::new(), false);
        for pair in lines.as_chunks::<2>().0 {
            let hit = (pair[0].trim(), pair[1].trim()) == (code, from);
            found |= hit;
            text += &format!("{}\n{}\n", pair[0], if hit { to } else { pair[1] });
        }
        assert!(found, "{code} {from}");
        let mut d = read_dxf(text.as_bytes()).unwrap();
        let b = std::sync::Arc::make_mut(d.blocks.values_mut().next().unwrap());
        b.entities.modify_each(|_| Some(()), |e, ()| e.kind.transform(&Mat3::scale(3.0, 3.0)));
        let saved = save(&d);
        read_dxf(saved.as_bytes()).unwrap();
        for h in [MTEXT, RIGHT, ATTDEF] {
            for (_, _, t) in written(&saved, h).1 {
                assert!(t.iter().all(|(_, v)| v.parse::<f64>().is_ok_and(f64::is_finite)), "{code} {to}: {t:?}");
            }
        }
    }
}
