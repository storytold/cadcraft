//! Multiline attributes (DXF attribute type 2, or 4 for a definition): their text is embedded
//! MTEXT after the attribute's own groups (`101 Embedded Object`). It is read, drawn, written
//! back and survives a save; edits to the value replace it.
//!
//! The fixture is synthetic, laid out as the DXF Reference describes these attributes: block TAG
//! with a multiline definition LABEL, and a reference whose LABEL attribute has its own text.

use cadcraft_doc::{Drawing, EntityKind, HAlign, MTextBackground, VAlign};
use cadcraft_io::{SaveOptions, Version, read_dxf};

/// DXF text from lines of `code value` (the value may be empty).
fn dxf(src: &str) -> String {
    let mut out = String::new();
    for line in src.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (code, value) = line.split_once(' ').unwrap_or((line, ""));
        out.push_str(&format!("{code}\n{value}\n"));
    }
    out
}

const FIXTURE: &str = "
0 SECTION
2 HEADER
9 $ACADVER
1 AC1032
9 $HANDSEED
5 200
0 ENDSEC
0 SECTION
2 TABLES
0 TABLE
2 BLOCK_RECORD
5 1
330 0
100 AcDbSymbolTable
70 3
0 BLOCK_RECORD
5 1F
330 1
100 AcDbSymbolTableRecord
100 AcDbBlockTableRecord
2 *Model_Space
340 0
0 BLOCK_RECORD
5 1E
330 1
100 AcDbSymbolTableRecord
100 AcDbBlockTableRecord
2 *Paper_Space
340 0
0 BLOCK_RECORD
5 1D
330 1
100 AcDbSymbolTableRecord
100 AcDbBlockTableRecord
2 TAG
340 0
0 ENDTAB
0 ENDSEC
0 SECTION
2 BLOCKS
0 BLOCK
5 20
330 1F
100 AcDbEntity
8 0
100 AcDbBlockBegin
2 *Model_Space
70 0
10 0
20 0
30 0
3 *Model_Space
1
0 ENDBLK
5 21
330 1F
100 AcDbEntity
8 0
100 AcDbBlockEnd
0 BLOCK
5 24
330 1D
100 AcDbEntity
8 0
100 AcDbBlockBegin
2 TAG
70 2
10 0
20 0
30 0
3 TAG
1
0 LINE
5 30
330 1D
100 AcDbEntity
8 0
100 AcDbLine
10 0
20 0
30 0
11 20
21 0
31 0
0 ATTDEF
5 31
330 1D
100 AcDbEntity
8 0
100 AcDbText
10 2
20 2
30 0
40 2
1 SITE NAME
7 Standard
72 1
11 10
21 3
31 0
100 AcDbAttributeDefinition
280 0
3 Site
2 LABEL
70 0
73 0
74 1
280 1
71 4
72 0
11 10
21 3
31 0
101 Embedded Object
10 10
20 3
30 0
40 2
41 0
46 0
71 8
72 5
1 SITE\\PNAME
7 Standard
73 1
44 1
0 ENDBLK
5 25
330 1D
100 AcDbEntity
8 0
100 AcDbBlockEnd
0 ENDSEC
0 SECTION
2 ENTITIES
0 INSERT
5 40
330 1F
100 AcDbEntity
8 0
100 AcDbBlockReference
66 1
2 TAG
10 100
20 50
30 0
0 ATTRIB
5 41
330 40
100 AcDbEntity
8 0
100 AcDbText
10 102
20 52
30 0
40 2
1
7 Standard
72 1
11 110
21 53
31 0
100 AcDbAttribute
280 0
2 LABEL
70 0
74 1
280 1
71 2
72 1
11 110
21 53
31 0
101 Embedded Object
10 110
20 53
30 0
40 2
41 0
46 0
71 8
72 5
1 NORTH\\PWELL 7
7 Standard
73 1
44 1
0 SEQEND
5 42
330 40
100 AcDbEntity
8 0
0 ENDSEC
0 SECTION
2 OBJECTS
0 DICTIONARY
5 C
330 0
100 AcDbDictionary
281 1
0 ENDSEC
0 EOF
";

/// The drawing saved as the app saves it (`write`: its own version, AutoCAD 2018 here).
fn save(d: &Drawing) -> String {
    String::from_utf8(cadcraft_io::write(d, "x.dxf").unwrap()).unwrap()
}

fn reference(d: &Drawing) -> &cadcraft_doc::Insert {
    match d.model.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i) } else { None }) {
        Some(i) => i,
        None => panic!("no reference"),
    }
}

fn definition(d: &Drawing) -> &cadcraft_doc::Attrib {
    match d.block("TAG").and_then(|b| b.entities.iter().find_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a) } else { None })) {
        Some(a) => a,
        None => panic!("no definition"),
    }
}

#[test]
fn multiline_attributes_are_read_with_their_text() {
    let d = read_dxf(dxf(FIXTURE).as_bytes()).unwrap();
    let a = &reference(&d).attribs[0];
    assert_eq!(a.tag, "LABEL");
    assert_eq!(a.text.value, "NORTH\nWELL 7", "the value is the multiline text's plain text");
    let m = a.multiline.as_ref().expect("multiline");
    assert_eq!(m.mtext.contents, "NORTH\\PWELL 7");
    assert_eq!((m.mtext.insert.x, m.mtext.insert.y, m.mtext.attach), (110.0, 53.0, 8));
    // The attribute's own groups, not the embedded text's, give the single-line fields.
    assert_eq!(a.text.insert.x, 102.0);

    let ad = definition(&d);
    assert_eq!((ad.tag.as_str(), ad.prompt.as_str()), ("LABEL", "Site"));
    assert_eq!(ad.text.value, "SITE\nNAME");
    assert_eq!(ad.multiline.as_ref().map(|m| m.mtext.contents.as_str()), Some("SITE\\PNAME"));
    // The attribute subclass's 71 is its multiline flag (4, 2), not text generation flags.
    assert!(!ad.text.upside_down && !ad.text.backwards && !a.text.backwards && !a.text.upside_down);
}

#[test]
fn a_multiline_attribute_is_drawn() {
    let d = read_dxf(dxf(FIXTURE).as_bytes()).unwrap();
    let opts = cadcraft_render::Options::default();
    let with = cadcraft_render::build(&d, &cadcraft_doc::Space::Model, &opts);
    let mut bare = d.clone();
    let first = bare.model.iter().next().map(|e| e.handle);
    if let Some(e) = first {
        bare.model.modify(e, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs.clear();
            }
        });
    }
    let without = cadcraft_render::build(&bare, &cadcraft_doc::Space::Model, &opts);
    assert!(
        with.prims.len() > without.prims.len() + 4,
        "the attribute's two lines of text are drawn ({} vs {})",
        with.prims.len(),
        without.prims.len()
    );
    // Its text sits where the embedded text is: around (110, 53), bottom-centre attached.
    assert!(with.bounds.max.y > 53.5 && with.bounds.max.x > 105.0, "{:?}", with.bounds);
}

#[test]
fn multiline_attributes_survive_a_save() {
    let d = read_dxf(dxf(FIXTURE).as_bytes()).unwrap();
    let out = save(&d);
    assert_eq!(out.matches("Embedded Object").count(), 2, "the definition's and the attribute's");
    let again = read_dxf(out.as_bytes()).unwrap();
    assert_eq!(reference(&again).attribs[0], reference(&d).attribs[0]);
    assert_eq!(definition(&again), definition(&d));
    assert!(!definition(&again).text.upside_down && !reference(&again).attribs[0].text.backwards);
}

/// The background masks of the definition's and the attribute's multiline text.
fn masks(d: &Drawing) -> [Option<MTextBackground>; 2] {
    [definition(d), &reference(d).attribs[0]].map(|a| a.multiline.as_ref().and_then(|m| m.mtext.background.clone()))
}

/// [`FIXTURE`] with a mask in both embedded texts, where AutoCAD writes it: indexed colour, true
/// colour, and the drawing's background colour, each with a border offset of its own.
fn masked() -> [Drawing; 3] {
    ["90 1\n63 2\n45 1.25", "90 1\n63 5\n421 1193046\n45 2", "90 3\n45 1.75"].map(|mask| {
        let d = read_dxf(dxf(&FIXTURE.replace("73 1\n44 1\n", &format!("73 1\n44 1\n{mask}\n"))).as_bytes()).unwrap();
        assert!(masks(&d).iter().all(Option::is_some), "the fixture has both masks: {mask:?}");
        d
    })
}

#[test]
fn a_background_mask_survives_a_dxf_save() {
    for d in masked() {
        for version in [Version::R2007, Version::R2018] {
            let out = cadcraft_io::write_with(&d, "x.dxf", &SaveOptions { version: Some(version), binary: false }).unwrap();
            assert_eq!(masks(&read_dxf(&out).unwrap()), masks(&d), "{version:?}");
        }
    }
}

#[test]
fn an_edited_value_replaces_the_multiline_text() {
    let mut d = read_dxf(dxf(FIXTURE).as_bytes()).unwrap();
    let h = d.model.iter().next().map(|e| e.handle).unwrap();
    d.model.modify(h, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs[0].text.value = "SOUTH {A}\nWELL 8".into();
        }
    });
    let a = &reference(&d).attribs[0];
    assert_eq!(a.multiline_text().map(|m| m.contents), Some("SOUTH \\{A\\}\\PWELL 8".to_string()));
    let again = read_dxf(save(&d).as_bytes()).unwrap();
    assert_eq!(reference(&again).attribs[0].text.value, "SOUTH {A}\nWELL 8");
}

/// The fixture with the reference's attribute left-justified on its baseline: its text groups
/// carry no 72, 11 or 74, only its multiline header (71 2, 72 1, 11) does.
fn left_justified() -> String {
    dxf(&FIXTURE.replacen("72 1\n11 110\n21 53\n31 0\n100 AcDbAttribute", "100 AcDbAttribute", 1).replacen("70 0\n74 1\n", "70 0\n", 1))
}

/// An attribute's justification comes from its text groups (#2255). In a multiline attribute's
/// subclass 71, 72 and 11 are the multiline header and 73 the field length, not the justification,
/// alignment point and vertical justification (that is 74): a left-justified multiline attribute
/// was read as centred, and its next save moved its single-line text.
#[test]
fn justification_is_read_from_the_text_groups() {
    let d = read_dxf(left_justified().as_bytes()).unwrap();
    let left = |d: &Drawing| {
        let t = reference(d).attribs[0].text.clone();
        assert_eq!((t.halign, t.valign, t.align_pt), (HAlign::Left, VAlign::Baseline, None));
        assert_eq!((t.insert.x, t.insert.y), (102.0, 52.0));
    };
    left(&d);
    // The definition's field length (73 0) isn't its vertical justification (74 1).
    let ad = definition(&d);
    assert_eq!((ad.text.halign, ad.text.valign), (HAlign::Center, VAlign::Bottom));
    // Saved twice, it stays where it was, and so does the definition.
    let once = read_dxf(save(&d).as_bytes()).unwrap();
    left(&once);
    let twice = read_dxf(save(&once).as_bytes()).unwrap();
    left(&twice);
    assert_eq!(definition(&twice), definition(&d));
    // An older version written after a 2018 save places the text as one written directly.
    let r2000 = |d: &Drawing| {
        let out = cadcraft_io::write_with(d, "x.dxf", &SaveOptions { version: Some(Version::R2000), binary: false }).unwrap();
        reference(&read_dxf(&out).unwrap()).attribs[0].text.clone()
    };
    assert_eq!(r2000(&twice), r2000(&d));
}

/// The fixture with a single-line attribute on the reference, its justification (72) and
/// alignment point (11) after the `AcDbAttribute` marker, as some writers order them.
fn single_line(justification: i32) -> String {
    let attrib = format!(
        "100 AcDbText\n10 102\n20 52\n30 0\n40 2\n1 NORTH\n7 Standard\n100 AcDbAttribute\n280 0\n2 LABEL\n70 0\n\
         72 {justification}\n11 110\n21 53\n31 0\n74 0\n280 1\n"
    );
    let (head, rest) = FIXTURE.split_once("100 AcDbText\n10 102").expect("the attribute");
    let (_, tail) = rest.split_once("0 SEQEND").expect("its end");
    dxf(&format!("{head}{attrib}0 SEQEND{tail}"))
}

/// The definition takes its justification the same way: with none of its own, its multiline
/// header's 72 and 11 don't give it one.
#[test]
fn a_multiline_definition_takes_no_justification_from_its_header() {
    let src = FIXTURE.replacen("72 1\n11 10\n21 3\n31 0\n100 AcDbAttributeDefinition", "100 AcDbAttributeDefinition", 1);
    let d = read_dxf(dxf(&src.replacen("71 4\n72 0", "71 4\n72 1", 1)).as_bytes()).unwrap();
    let t = &definition(&d).text;
    assert_eq!((t.halign, t.align_pt), (HAlign::Left, None));
}

/// Only a multiline attribute has a multiline header: a single-line one keeps the justification
/// its attribute subclass gives.
#[test]
fn a_single_line_attribute_keeps_the_justification_of_its_subclass() {
    for (code, halign, point) in [(0, HAlign::Left, None), (1, HAlign::Center, Some((110.0, 53.0)))] {
        let d = read_dxf(single_line(code).as_bytes()).unwrap();
        for d in [&d, &read_dxf(save(&d).as_bytes()).unwrap()] {
            let t = &reference(d).attribs[0].text;
            assert_eq!((t.halign, t.align_pt.map(|p| (p.x, p.y))), (halign, point), "72 {code}");
        }
    }
}

/// An embedded-object marker (101) with nothing after it starts no multiline text: the attribute
/// is a single-line one and keeps the justification of its subclass.
#[test]
fn an_embedded_marker_with_nothing_after_it_leaves_the_attribute_single_line() {
    let reference_side = single_line(1).replacen("280\n1\n0\nSEQEND", "280\n1\n101\nEmbedded Object\n0\nSEQEND", 1);
    assert_ne!(reference_side, single_line(1));
    let d = read_dxf(reference_side.as_bytes()).unwrap();
    let a = &reference(&d).attribs[0];
    assert!(a.multiline.is_none());
    assert_eq!((a.text.halign, a.text.align_pt.map(|p| (p.x, p.y))), (HAlign::Center, Some((110.0, 53.0))));

    let (head, rest) = FIXTURE.split_once("7 Standard\n72 1\n11 10\n").expect("the definition");
    let (_, tail) = rest.split_once("0 ENDBLK").expect("its end");
    let own = "7 Standard\n100 AcDbAttributeDefinition\n280 0\n3 Site\n2 LABEL\n70 0\n72 1\n11 10\n21 3\n31 0\n74 1\n280 1\n";
    let d = read_dxf(dxf(&format!("{head}{own}101 Embedded Object\n0 ENDBLK{tail}")).as_bytes()).unwrap();
    let a = definition(&d);
    assert!(a.multiline.is_none());
    assert_eq!((a.text.halign, a.text.align_pt.map(|p| (p.x, p.y))), (HAlign::Center, Some((10.0, 3.0))));
}

/// An application's group (102) may hold the subclass marker's text: the text's own justification
/// before the real marker still counts.
#[test]
fn a_marker_inside_an_application_group_is_not_the_attribute_subclass() {
    let src = FIXTURE.replacen("0 ATTDEF\n5 31\n", "0 ATTDEF\n5 31\n102 {ACME\n100 AcDbAttributeDefinition\n102 }\n", 1);
    assert_ne!(src, FIXTURE);
    let d = read_dxf(dxf(&src).as_bytes()).unwrap();
    let t = &definition(&d).text;
    assert_eq!((t.halign, t.valign, t.align_pt.map(|p| (p.x, p.y))), (HAlign::Center, VAlign::Bottom, Some((10.0, 3.0))));
}

#[test]
fn files_before_2007_get_single_line_attributes() {
    let d = read_dxf(dxf(FIXTURE).as_bytes()).unwrap();
    let out =
        String::from_utf8(cadcraft_io::write_with(&d, "x.dxf", &SaveOptions { version: Some(Version::R2004), binary: false }).unwrap()).unwrap();
    assert!(!out.contains("Embedded Object"));
    let again = read_dxf(out.as_bytes()).unwrap();
    let a = &reference(&again).attribs[0];
    assert!(a.multiline.is_none());
    // Single-line text can't hold a line break: the text stays, on one line.
    assert_eq!(a.text.value, "NORTH WELL 7");
}

#[test]
fn damaged_embedded_text_does_not_panic() {
    for (from, to) in [
        ("101 Embedded Object\n10 110", "101 Embedded Object"),
        ("71 8\n72 5\n1 NORTH", "71 99\n72 5\n1 NORTH"),
        ("40 2\n41 0\n46 0\n71 8", "40 nan\n41 -5\n46 x\n71 8"),
    ] {
        let src = FIXTURE.replacen(from, to, 1);
        let d = read_dxf(dxf(&src).as_bytes()).unwrap();
        let _ = cadcraft_render::build(&d, &cadcraft_doc::Space::Model, &cadcraft_render::Options::default());
        let _ = read_dxf(save(&d).as_bytes()).unwrap();
    }
}

#[test]
fn entmod_leaves_the_embedded_text_alone() {
    // entget and entmod convert the carets of the attribute's own groups, not the embedded MTEXT's,
    // which has its own encoding: `^ J` there is a caret and a J, not a line feed.
    let d = read_dxf(dxf(FIXTURE).replace("SITE\\PNAME", "SITE^ JNAME").as_bytes()).unwrap();
    let Some(e) = d.block("TAG").and_then(|b| b.entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_)))) else {
        panic!("no definition");
    };
    let (kind, groups) = cadcraft_io::entity_groups(&d, e);
    let embedded: Vec<String> = groups.iter().skip_while(|t| t.code != 101).filter(|t| t.code == 1).map(|t| t.str()).collect();
    assert_eq!(embedded, ["SITE^ JNAME"]);
    let Some((_, EntityKind::AttDef(a))) = cadcraft_io::entity_from_groups(&kind, &groups) else { panic!("no ATTDEF") };
    assert_eq!(a.multiline.map(|m| m.mtext.contents), Some("SITE^JNAME".to_string()));
}

/// The fixture with the attribute's single-line string (group 1) the first line as AutoCAD
/// fills it, and its multiline part's alignment point (the 11 after `71 2`) away from the
/// embedded text's insertion point (#4174).
fn stored_line_fixture() -> String {
    FIXTURE
        .replacen("40 2\n1\n7 Standard", "40 2\n1 FIRST\n7 Standard", 1)
        .replacen("71 2\n72 1\n11 110\n21 53\n31 0", "71 2\n72 1\n11 5\n21 6\n31 7", 1)
        .replacen("1 NORTH\\PWELL 7", "1 {\\W0.9;FIRST} LINE\\PSECOND", 1)
}

/// The alignment point [`stored_line_fixture`] has.
const AS_READ: (f64, f64, f64) = (5.0, 6.0, 7.0);

/// The saved ATTRIB's group 1 and the alignment point after its `71 2`.
fn saved_line_and_point(out: &str) -> (String, (f64, f64, f64)) {
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks(2).filter_map(|c| Some((*c.first()?, *c.get(1)?))).collect();
    let start = pairs.iter().position(|p| *p == ("0", "ATTRIB")).expect("an ATTRIB");
    let rec: Vec<_> = pairs.iter().skip(start + 1).take_while(|p| p.0 != "0").collect();
    let line = rec.iter().find(|p| p.0 == "1").map(|p| p.1.to_string()).unwrap_or_default();
    let after: Vec<_> = rec.iter().skip_while(|p| ***p != ("71", "2")).collect();
    let num = |code: &str| after.iter().find(|p| p.0 == code).and_then(|p| p.1.parse::<f64>().ok()).unwrap_or(f64::NAN);
    (line, (num("11"), num("21"), num("31")))
}

#[test]
fn an_unedited_multiline_attribute_keeps_its_single_line_and_alignment_point() {
    let d = read_dxf(dxf(&stored_line_fixture()).as_bytes()).unwrap();
    assert_eq!(reference(&d).attribs[0].text.value, "FIRST LINE\nSECOND");
    let out = save(&d);
    assert_eq!(saved_line_and_point(&out), ("FIRST".to_string(), AS_READ));
    // Read again, it is still as AutoCAD saved it.
    assert_eq!(saved_line_and_point(&save(&read_dxf(out.as_bytes()).unwrap())), ("FIRST".to_string(), AS_READ));
}

#[test]
fn an_edited_or_moved_multiline_attribute_rebuilds_its_single_line_and_alignment_point() {
    let d = read_dxf(dxf(&stored_line_fixture()).as_bytes()).unwrap();
    let h = d.model.iter().next().map(|e| e.handle).unwrap();
    let mut edited = d.clone();
    edited.model.modify(h, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs[0].text.value = "OTHER\nTEXT".into();
        }
    });
    let (line, point) = saved_line_and_point(&save(&edited));
    assert_eq!(line, "OTHER TEXT", "an edited value is saved with its own line");
    assert_ne!(point, AS_READ, "and its own point");
    let mut moved = d.clone();
    moved.model.modify(h, |e| e.kind.transform(&cadcraft_geom::Mat3::translate(cadcraft_geom::Vec2::new(100.0, 0.0))));
    let (line, (x, ..)) = saved_line_and_point(&save(&moved));
    assert!(x > 100.0, "a moved attribute's alignment point moves with it: {x}");
    assert_eq!(line, "FIRST LINE SECOND", "and its line is made again from its value");
}

#[test]
fn the_alignment_point_as_read_goes_through_a_transform_with_the_text() {
    use cadcraft_geom::{Mat3, Vec2};
    let d = read_dxf(dxf(&stored_line_fixture()).as_bytes()).unwrap();
    let m = reference(&d).attribs[0].multiline.clone().unwrap();
    let point = |m: &cadcraft_doc::MultilineAttrib| m.single_line.as_ref().and_then(|s| s.align).map(|p| (p.x, p.y, p.z));
    assert_eq!(point(&m), Some(AS_READ));
    let mirrored = m.transformed(&Mat3::mirror(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)));
    assert_eq!(point(&mirrored), Some((AS_READ.0, -AS_READ.1, AS_READ.2)));
}

#[test]
fn an_application_point_is_not_taken_for_the_alignment_point() {
    // An application-defined group between the attribute-type flag and the multiline part's
    // alignment point holds the application's own 11, not the attribute's.
    let src = stored_line_fixture().replacen("71 2\n72 1\n11 5", "71 2\n102 {ACME_APP\n11 999\n21 999\n31 0\n102 }\n72 1\n11 5", 1);
    let d = read_dxf(dxf(&src).as_bytes()).unwrap();
    assert_eq!(saved_line_and_point(&save(&d)).1, AS_READ);
}

#[test]
fn an_application_extrusion_does_not_tilt_the_attribute() {
    // An application's 210 says nothing of the attribute's plane: both fields are kept as read.
    for app in ["210 1", "230 -1"] {
        let src = stored_line_fixture().replacen("71 2\n72 1\n11 5", &format!("71 2\n102 {{ACME_APP\n{app}\n102 }}\n72 1\n11 5"), 1);
        let d = read_dxf(dxf(&src).as_bytes()).unwrap();
        assert_eq!(saved_line_and_point(&save(&d)), ("FIRST".to_string(), AS_READ), "{app}");
        // And it does not move the text the point is kept beside.
        let plain = read_dxf(dxf(&stored_line_fixture()).as_bytes()).unwrap();
        let text = |d: &Drawing| reference(d).attribs[0].text.clone();
        assert_eq!(text(&d), text(&plain), "{app}");
    }
}

/// The first group 1 of `tags`.
fn group_1(tags: &[craft_dxf::Tag]) -> String {
    tags.iter().find(|t| t.code == 1).map(|t| t.str()).unwrap_or_default()
}

#[test]
fn autolisp_sees_the_whole_value_as_group_1() {
    // `entmod` sets the whole value from group 1, so `entget` gives the value there, not the
    // first line the file kept (#4174).
    let src = stored_line_fixture().replacen("1 SITE NAME", "1 SITE", 1);
    let d = read_dxf(dxf(&src).as_bytes()).unwrap();
    let e = d.model.iter().next().unwrap();
    let (_, attrib) = cadcraft_io::entity_sub_record(&d, e, 0).unwrap();
    assert_eq!(group_1(&attrib), "FIRST LINE\nSECOND");
    let Some(e) = d.block("TAG").and_then(|b| b.entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_)))) else {
        panic!("no definition");
    };
    let (kind, mut groups) = cadcraft_io::entity_groups(&d, e);
    assert_eq!(group_1(&groups), "SITE\nNAME");
    // A list made back into an ATTDEF keeps nothing as read: its group 1 follows its value.
    if let Some(t) = groups.iter_mut().find(|t| t.code == 1) {
        *t = craft_dxf::Tag::s(1, "SITE");
    }
    let Some((_, EntityKind::AttDef(a))) = cadcraft_io::entity_from_groups(&kind, &groups) else { panic!("no ATTDEF") };
    assert!(a.single_line_as_read().is_none());
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_dwg_keeps_nothing_as_read_for_a_dxf_save() {
    cadcraft_io::dwg_worker::allow_in_process();
    // A DWG is read through DXF groups its converter made, not as AutoCAD saved them.
    let d = read_dxf(dxf(&stored_line_fixture()).as_bytes()).unwrap();
    let dwg = cadcraft_io::write_with(&d, "x.dwg", &SaveOptions { version: Some(Version::R2018), binary: false }).unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    let a = &reference(&back).attribs[0];
    assert!(a.multiline.as_ref().is_some_and(|m| m.single_line.is_none()), "{:?}", a.multiline);
    let (line, _) = saved_line_and_point(&save(&back));
    assert_eq!(line, "FIRST LINE SECOND");
}
