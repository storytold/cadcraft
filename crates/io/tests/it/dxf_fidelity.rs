//! FF7: what another program's DXF keeps through open → save → reopen in CADCraft: the handles
//! of table records, blocks, the objects CADCraft rewrites (layouts, dictionaries, scales…), the
//! objects it keeps without modelling them, attributes and sequence ends.
//!
//! The fixture is synthetic, written from the public DXF Reference: a drawing as another program
//! might save it.

use std::collections::HashMap;

use cadcraft_doc::{Common, DashElement, Drawing, EntityKind, Handle, Image, LayerState, Layout, Line, Linetype, Polyline3d, RawTag, Space};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_io::read_dxf;
use craft_dxf::{Tag, records, sections};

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
9 $ACADMAINTVER
70 105
9 $DWGCODEPAGE
3 ANSI_1252
9 $MEASUREMENT
70 1
9 $DGNFRAME
280 2
9 $OSMODE
70 4133
9 $UCSORG
10 1
20 2
30 3
9 $PELEVATION
40 2.5
9 $VERSIONGUID
2 {00000000-0000-0000-0000-000000000001}
9 $DRAGVS
349 1C0
9 $INTERFEREOBJVS
345 999
9 $DIMSTYLE
2 Standard
9 $DIMZIN
70 3
9 $DIMTXT
40 0.18
9 $HANDSEED
5 400
0 ENDSEC
0 SECTION
2 TABLES
0 TABLE
2 LTYPE
5 5
330 0
100 AcDbSymbolTable
70 3
0 LTYPE
5 14
330 5
100 AcDbSymbolTableRecord
100 AcDbLinetypeTableRecord
2 ByBlock
70 0
3
72 65
73 0
40 0
0 LTYPE
5 15
330 5
100 AcDbSymbolTableRecord
100 AcDbLinetypeTableRecord
2 ByLayer
70 0
3
72 65
73 0
40 0
0 LTYPE
5 16
330 5
100 AcDbSymbolTableRecord
100 AcDbLinetypeTableRecord
2 Continuous
70 0
3 Solid line
72 65
73 0
40 0
0 ENDTAB
0 TABLE
2 LAYER
5 2
330 0
100 AcDbSymbolTable
70 2
0 LAYER
5 10
330 2
100 AcDbSymbolTableRecord
100 AcDbLayerTableRecord
2 0
70 0
62 7
6 Continuous
0 LAYER
5 1A0
330 2
100 AcDbSymbolTableRecord
100 AcDbLayerTableRecord
2 WALLS
70 0
62 1
6 Continuous
0 ENDTAB
0 TABLE
2 STYLE
5 3
330 0
100 AcDbSymbolTable
70 2
0 STYLE
5 11
330 3
100 AcDbSymbolTableRecord
100 AcDbTextStyleTableRecord
2 Standard
70 0
40 0
41 1
50 0
71 0
42 0.2
3 txt
4
0 STYLE
5 1A1
330 3
100 AcDbSymbolTableRecord
100 AcDbTextStyleTableRecord
2
70 1
40 0
41 1
50 0
71 0
42 0.2
3 ltypeshp.shx
4
0 ENDTAB
0 TABLE
2 APPID
5 9
330 0
100 AcDbSymbolTable
70 2
0 APPID
5 12
330 9
100 AcDbSymbolTableRecord
100 AcDbRegAppTableRecord
2 ACAD
70 0
0 APPID
5 1A2
330 9
100 AcDbSymbolTableRecord
100 AcDbRegAppTableRecord
2 ACME
70 0
0 ENDTAB
0 TABLE
2 DIMSTYLE
5 A
330 0
100 AcDbSymbolTable
70 1
100 AcDbDimStyleTable
71 0
0 DIMSTYLE
105 27
330 A
100 AcDbSymbolTableRecord
100 AcDbDimStyleTableRecord
2 Standard
70 0
78 8
140 0.18
0 ENDTAB
0 TABLE
2 BLOCK_RECORD
5 1
330 0
100 AcDbSymbolTable
70 4
0 BLOCK_RECORD
5 1F
330 1
100 AcDbSymbolTableRecord
100 AcDbBlockTableRecord
2 *Model_Space
340 22
0 BLOCK_RECORD
5 1B
330 1
100 AcDbSymbolTableRecord
100 AcDbBlockTableRecord
2 *Paper_Space
340 1E
0 BLOCK_RECORD
5 1A3
330 1
100 AcDbSymbolTableRecord
100 AcDbBlockTableRecord
2 DOOR
340 0
70 0
280 1
0 BLOCK_RECORD
5 1A4
330 1
100 AcDbSymbolTableRecord
100 AcDbBlockTableRecord
2 *D1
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
5 1C
330 1B
100 AcDbEntity
67 1
8 0
100 AcDbBlockBegin
2 *Paper_Space
70 0
10 0
20 0
30 0
3 *Paper_Space
1
0 ENDBLK
5 1D
330 1B
100 AcDbEntity
67 1
8 0
100 AcDbBlockEnd
0 BLOCK
5 1A5
330 1A3
100 AcDbEntity
8 0
100 AcDbBlockBegin
2 DOOR
70 0
10 0
20 0
30 0
3 DOOR
1
0 LINE
5 1AA
330 1A3
100 AcDbEntity
8 0
100 AcDbLine
10 0
20 0
30 0
11 1
21 0
31 0
0 ENDBLK
5 1A6
330 1A3
100 AcDbEntity
8 0
100 AcDbBlockEnd
0 BLOCK
5 1A7
330 1A4
100 AcDbEntity
8 0
100 AcDbBlockBegin
2 *D1
70 1
10 0
20 0
30 0
3 *D1
1
0 LINE
5 1A9
330 1A4
100 AcDbEntity
8 0
100 AcDbLine
10 0
20 5
30 0
11 10
21 5
31 0
0 ENDBLK
5 1A8
330 1A4
100 AcDbEntity
8 0
100 AcDbBlockEnd
0 ENDSEC
0 SECTION
2 ENTITIES
0 CIRCLE
5 300
330 1F
100 AcDbEntity
8 0
100 AcDbCircle
10 5
20 0
30 0
40 1
210 0
220 0
230 -1
0 ARC
5 301
330 1F
100 AcDbEntity
8 0
100 AcDbCircle
10 5
20 1
30 0
40 2
210 0
220 0
230 -1
100 AcDbArc
50 10
51 80
0 ELLIPSE
5 302
330 1F
100 AcDbEntity
8 0
100 AcDbEllipse
10 0
20 10
30 0
11 3
21 0
31 0
210 0
220 0
230 -1
40 0.5
41 0.5
42 2
0 LWPOLYLINE
5 303
330 1F
100 AcDbEntity
8 0
100 AcDbPolyline
90 2
70 0
10 1
20 1
42 0.5
10 4
20 1
210 0
220 0
230 -1
0 LEADER
5 304
330 1F
100 AcDbEntity
8 0
100 AcDbLeader
3 Standard
71 1
72 0
76 2
10 0
20 0
30 0
10 2
20 2
30 0
210 0
220 0
230 -1
0 SOLID
5 305
330 1F
100 AcDbEntity
8 0
100 AcDbTrace
10 1
20 1
30 0
11 2
21 1
31 0
12 1
22 2
32 0
13 2
23 2
33 0
210 0
220 0
230 -1
0 INSERT
5 306
330 1F
100 AcDbEntity
8 0
100 AcDbBlockReference
2 DOOR
10 3
20 4
30 0
41 1
42 2
43 1
50 30
210 0
220 0
230 -1
0 INSERT
5 307
330 1F
100 AcDbEntity
8 WALLS
100 AcDbBlockReference
66 1
2 DOOR
10 20
20 20
30 0
0 ATTRIB
5 308
330 307
100 AcDbEntity
8 WALLS
100 AcDbText
10 20
20 21
30 0
40 0.25
1 first
7 Standard
100 AcDbAttribute
280 0
2 TAG1
70 0
280 0
71 2
72 1
11 20
21 21
31 0
101 Embedded Object
10 20
20 21
30 0
40 0.25
41 0
46 0
71 1
72 5
1 first
7 Standard
73 1
44 1
0 ATTRIB
5 309
330 307
100 AcDbEntity
8 WALLS
100 AcDbText
10 20
20 22.375
30 0
40 0.25
1 second
7 Standard
72 0
11 20
21 22.5
31 0
100 AcDbAttribute
2 TAG2
70 0
73 0
74 2
0 SEQEND
5 30A
330 307
100 AcDbEntity
8 WALLS
0 DIMENSION
5 30B
330 1F
100 AcDbEntity
8 0
100 AcDbDimension
2 *D1
10 10
20 5
30 0
11 5
21 7.3
31 0
70 32
1
3 Standard
42 10
100 AcDbAlignedDimension
13 0
23 0
33 0
14 10
24 0
34 0
50 0
100 AcDbRotatedDimension
0 LINE
5 30C
330 1F
100 AcDbEntity
8 0
100 AcDbLine
10 0
20 30
30 0
11 5
21 30
31 0
1001 ACME
1000 layer-ref
1005 1A0
0 ENDSEC
0 SECTION
2 OBJECTS
0 DICTIONARY
5 C
330 0
100 AcDbDictionary
281 1
3 ACAD_GROUP
350 D
3 ACAD_LAYOUT
350 1A
3 ACAD_SCALELIST
350 1C1
3 ACAD_VISUALSTYLE
350 1BF
3 ACME_DATA
350 1C5
0 DICTIONARY
5 D
330 C
100 AcDbDictionary
281 1
0 DICTIONARY
5 1A
330 C
100 AcDbDictionary
281 1
3 Layout1
350 1E
3 Model
350 22
0 LAYOUT
5 22
330 1A
100 AcDbPlotSettings
1
2 none_device
4 ISO_A4_(210.00_x_297.00_MM)
6
40 0
41 0
42 0
43 0
44 210
45 297
70 688
72 1
73 0
74 1
100 AcDbLayout
1 Model
70 1
71 0
330 1F
0 LAYOUT
5 1E
330 1A
100 AcDbPlotSettings
1
2 none_device
4 ISO_A4_(210.00_x_297.00_MM)
6
40 0
41 0
42 0
43 0
44 210
45 297
70 688
72 0
73 0
74 5
100 AcDbLayout
1 Layout1
70 1
71 1
330 1B
0 DICTIONARY
5 1BF
330 C
100 AcDbDictionary
281 1
3 2dWireframe
350 1C0
0 VISUALSTYLE
5 1C0
330 1BF
100 AcDbVisualStyle
2 2dWireframe
70 4
0 DICTIONARY
5 1C1
330 C
100 AcDbDictionary
281 1
3 A0
350 1C2
3 A1
350 1C3
0 SCALE
5 1C2
330 1C1
100 AcDbScale
70 0
300 1:1
140 1
141 1
290 1
0 SCALE
5 1C3
330 1C1
100 AcDbScale
70 0
300 1:2
140 1
141 2
290 0
0 XRECORD
5 1C5
330 C
100 AcDbXrecord
280 1
1 acme-data
340 1C3
0 ENDSEC
0 EOF
";

fn fixture() -> String {
    dxf(FIXTURE)
}

/// Saved as a DXF of the drawing's own version (2018 for the fixture).
fn save(d: &Drawing) -> String {
    String::from_utf8(cadcraft_io::write(d, "x.dxf").expect("save")).expect("text")
}

/// Every record of a DXF text with its section: (section, type, groups).
fn recs(text: &str) -> Vec<(String, String, Vec<Tag>)> {
    let tags = craft_dxf::parse(text.as_bytes()).expect("parse");
    sections(&tags).into_iter().flat_map(|s| records(&s.tags).into_iter().map(move |(k, t)| (s.name.clone(), k, t))).collect()
}

fn val(t: &[Tag], code: i32) -> Option<String> {
    t.iter().find(|x| x.code == code).map(|x| x.str().trim().to_string())
}

/// The last group `code` of a record: a LAYOUT's name and block record come after its plot settings'.
fn last(t: &[Tag], code: i32) -> Option<String> {
    t.iter().rfind(|x| x.code == code).map(|x| x.str().trim().to_string())
}

fn handle_of(t: &[Tag]) -> Option<String> {
    t.iter().find(|x| x.code == 5 || x.code == 105).map(|x| x.str().trim().to_ascii_uppercase())
}

/// The handle of the record of type `kind` whose group `code` is `value`.
fn find(text: &str, kind: &str, code: i32, value: &str) -> Option<String> {
    recs(text)
        .into_iter()
        .find(|(_, k, t)| k == kind && val(t, code).is_some_and(|v| v.eq_ignore_ascii_case(value)))
        .and_then(|(_, _, t)| handle_of(&t))
}

/// The groups of the record with handle `h`.
fn record(text: &str, h: &str) -> Vec<Tag> {
    recs(text).into_iter().find(|(s, _, t)| s != "HEADER" && handle_of(t).as_deref() == Some(h)).map(|(_, _, t)| t).unwrap_or_default()
}

/// Every record handle of a DXF text, with how many records have it.
fn handle_counts(text: &str) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    for (s, _, t) in recs(text) {
        if s != "HEADER"
            && let Some(h) = handle_of(&t)
        {
            *out.entry(h).or_insert(0) += 1;
        }
    }
    out
}

/// FF7: every record of another program's file keeps its handle on save: table records and
/// tables, blocks, the objects CADCraft rewrites from its model (dictionaries, layouts, scales),
/// those it keeps unmodelled, attributes and sequence ends; and references follow.
#[test]
fn records_and_objects_keep_their_handles() {
    let src = fixture();
    let d = read_dxf(src.as_bytes()).expect("read");
    let out = save(&d);
    for (kind, code, name, h) in [
        ("LAYER", 2, "0", "10"),
        ("LAYER", 2, "WALLS", "1A0"),
        ("LTYPE", 2, "ByBlock", "14"),
        ("LTYPE", 2, "Continuous", "16"),
        ("STYLE", 2, "Standard", "11"),
        ("APPID", 2, "ACME", "1A2"),
        ("DIMSTYLE", 2, "Standard", "27"),
        ("BLOCK_RECORD", 2, "*Model_Space", "1F"),
        ("BLOCK_RECORD", 2, "DOOR", "1A3"),
        ("BLOCK_RECORD", 2, "*D1", "1A4"),
        ("TABLE", 2, "LAYER", "2"),
        ("TABLE", 2, "BLOCK_RECORD", "1"),
        ("BLOCK", 2, "DOOR", "1A5"),
        ("BLOCK", 2, "*D1", "1A7"),
        ("VISUALSTYLE", 2, "2dWireframe", "1C0"),
        ("SCALE", 300, "1:2", "1C3"),
        ("XRECORD", 1, "acme-data", "1C5"),
        ("ATTRIB", 2, "TAG1", "308"),
        ("ATTRIB", 2, "TAG2", "309"),
    ] {
        assert_eq!(find(&out, kind, code, name).as_deref(), Some(h), "{kind} {name}");
    }
    assert_eq!(find(&out, "SEQEND", 330, "307").as_deref(), Some("30A"));
    assert!(record(&out, "1E").iter().any(|t| t.code == 1 && t.str() == "Layout1"), "LAYOUT Layout1");
    let nod = recs(&out).into_iter().find(|(s, k, _)| s == "OBJECTS" && k == "DICTIONARY").and_then(|(_, _, t)| handle_of(&t));
    assert_eq!(nod.as_deref(), Some("C"), "the named object dictionary");
    let layouts = recs(&out).into_iter().find(|(_, k, t)| k == "DICTIONARY" && t.iter().any(|x| x.code == 3 && x.str() == "Layout1"));
    assert_eq!(layouts.and_then(|(_, _, t)| handle_of(&t)).as_deref(), Some("1A"), "ACAD_LAYOUT");
    // References follow: the XRECORD's scale, the LINE's xdata naming the layer; the layout's
    // block record.
    assert_eq!(val(&record(&out, "1C5"), 340).as_deref(), Some("1C3"));
    let line = record(&out, "30C");
    assert!(line.iter().any(|t| t.code == 1005 && t.str().trim() == "1A0"), "xdata 1005 names layer WALLS");
    assert_eq!(val(&record(&out, "1E"), 330), Some("1A".to_string()));
    // No handle twice.
    assert!(handle_counts(&out).values().all(|n| *n == 1), "duplicate handles");
    // Saving again changes nothing.
    let back = read_dxf(out.as_bytes()).expect("reopen");
    let again = save(&back);
    assert_eq!(find(&again, "LAYER", 2, "WALLS").as_deref(), Some("1A0"));
    assert_eq!(find(&again, "ATTRIB", 2, "TAG1").as_deref(), Some("308"));
}

/// FF7: a role's handle that the drawing now gives to something else (here an entity) is not
/// taken back; that record gets a new handle and every handle stays unique.
#[test]
fn a_handle_now_in_use_is_not_taken_back() {
    let src = fixture().replace("5\n1A0\n330\n2\n", "5\n300\n330\n2\n");
    assert_ne!(src, fixture());
    let d = read_dxf(src.as_bytes()).expect("read");
    let out = save(&d);
    let walls = find(&out, "LAYER", 2, "WALLS").expect("WALLS");
    assert_ne!(walls, "300");
    assert!(recs(&out).iter().any(|(_, k, t)| k == "CIRCLE" && handle_of(t).as_deref() == Some("300")), "the circle keeps 300");
    assert!(handle_counts(&out).values().all(|n| *n == 1), "duplicate handles");
}

/// A kept object keeps its handle when no record has it, also the one right above the highest
/// record that takes its handle back: the header's next free handle, which that raises, holds
/// no record.
#[test]
fn a_kept_object_just_above_the_highest_restored_record_keeps_its_handle() {
    // CADCraft's own file, whose saved next handle is below the handles a program later gave.
    let own = save(&read_dxf(fixture().as_bytes()).expect("read")).replace("\r\n", "\n");
    let walls = find(&own, "LAYER", 2, "WALLS").expect("WALLS");
    let note = find(&own, "XRECORD", 1, "acme-data").expect("the kept XRECORD");
    let (high, above) = ("2000", "2001");
    let moved = |text: &str, from: &str, to: &str| text.replace(&format!("\n{from}\n"), &format!("\n{to}\n"));
    let src = moved(&moved(&own, &walls, high), &note, above);
    assert_ne!(src, own);
    let out = save(&read_dxf(src.as_bytes()).expect("read"));
    assert_eq!(find(&out, "LAYER", 2, "WALLS").as_deref(), Some(high));
    assert_eq!(find(&out, "XRECORD", 1, "acme-data").as_deref(), Some(above));
    assert_numbered(&out);
}

/// The handle-keeping pass with hostile handles: every role's handle at the top of the range,
/// handles that don't parse, a seed below everything. Nothing panics and the output reads.
#[test]
fn hostile_handles_never_panic() {
    let base = fixture();
    let variants = [
        base.replace("5\n1A0\n", "5\nFFFFFFFFFFFFFFFF\n")
            .replace("5\n1E\n", "5\nFFFFFFFFFFFFFFFE\n")
            .replace("$HANDSEED\n5\n400\n", "$HANDSEED\n5\nFFFFFFFFFFFFFFFF\n"),
        base.replace("5\n1A0\n", "5\nZZ\n").replace("5\n14\n", "5\n-1\n").replace("$HANDSEED\n5\n400\n", "$HANDSEED\n5\n1\n"),
        base.replace("5\n1C3\n", "5\n1C2\n").replace("5\n308\n", "5\n307\n"),
    ];
    let mut saved = 0;
    for (i, v) in variants.iter().enumerate() {
        assert_ne!(v, &base, "variant {i}");
        let Ok(d) = read_dxf(v.as_bytes()) else { continue };
        saved += 1;
        let out = save(&d);
        assert!(read_dxf(out.as_bytes()).is_ok(), "variant {i}");
        let mut seen = std::collections::HashSet::new();
        let twice: Vec<_> = handle_counts(&out).into_iter().filter(|(h, n)| *n > 1 && seen.insert(h.clone())).collect();
        assert!(twice.is_empty(), "variant {i}: {twice:?}");
    }
    assert!(saved > 0, "no hostile variant reached save");
}

/// A kept object whose handle a record CADCraft writes now has gets a new handle, and that new
/// handle is never one a later kept object keeps: the fixture's xrecord has the handle of a
/// layer (a hostile file), and a second kept xrecord after it has the handle the first one would
/// be given.
#[test]
fn a_new_handle_for_a_kept_object_is_not_a_later_ones() {
    let xrecord = |text: &str, value: &str| {
        recs(text).into_iter().find(|(_, k, t)| k == "XRECORD" && val(t, 1).as_deref() == Some(value)).and_then(|(_, _, t)| handle_of(&t))
    };
    let normal = save(&read_dxf(fixture().as_bytes()).expect("read"));
    // A handle a record the writer writes keeps from the file: the layer WALLS's (FF7).
    let own = find(&normal, "LAYER", 2, "WALLS").expect("WALLS");
    let renumber = |src: &str, to: &str| src.replacen("5\n1C5\n", &format!("5\n{to}\n"), 1).replacen("350\n1C5\n", &format!("350\n{to}\n"), 1);
    let base = renumber(&fixture(), &own);
    assert_ne!(base, fixture());
    // The handle the kept xrecord gets then: the one handle that save has and the plain one hasn't.
    let normal_handles = handle_counts(&normal);
    let first = save(&read_dxf(base.as_bytes()).expect("read"));
    let fresh: Vec<String> = handle_counts(&first).into_keys().filter(|h| !normal_handles.contains_key(h)).collect();
    let [given] = fresh.as_slice() else { panic!("one new handle: {fresh:?}") };
    assert_eq!(xrecord(&first, "acme-data").as_ref(), Some(given));
    // A second kept xrecord, after it, read with that handle.
    let entry = format!("3\nACME_DATA\n350\n{own}\n");
    let end = "acme-data\n340\n1C3\n";
    assert!(base.contains(&entry) && base.contains(end));
    let src = base.replacen(&entry, &format!("{entry}3\nACME_SECOND\n350\n{given}\n"), 1).replacen(
        end,
        &format!("{end}0\nXRECORD\n5\n{given}\n330\nC\n100\nAcDbXrecord\n280\n1\n1\nacme-second\n"),
        1,
    );
    let out = save(&read_dxf(src.as_bytes()).expect("read"));
    let dup: Vec<_> = handle_counts(&out).into_iter().filter(|(_, n)| *n > 1).collect();
    assert!(dup.is_empty(), "duplicate handles {dup:?}");
    assert_eq!(xrecord(&out, "acme-second").as_ref(), Some(given), "the second keeps its handle");
    assert!(xrecord(&out, "acme-data").is_some_and(|h| h != own && h != *given));
}

/// What a record holds: its section, type and groups.
type Content = (String, String, Vec<(i32, String)>);

/// Every record with a handle, by that handle, with what it holds: a record that has another's
/// handle shows in the groups that differ. Not the record of CADCraft's saved next handle, which
/// holds the number that moves with every object added.
fn numbered(text: &str) -> HashMap<String, Content> {
    let held = |s: String, k: String, t: Vec<Tag>| (s, k, t.iter().map(|g| (g.code, g.str().trim().to_string())).collect());
    let seed_record = recs(text).iter().find_map(|(_, _, t)| {
        let at = t.iter().position(|g| g.code == 3 && g.str().trim() == "CADCRAFT_HANDSEED")?;
        t.get(at + 1).map(|g| g.str().trim().to_ascii_uppercase())
    });
    let all = recs(text).into_iter().filter(|(s, _, _)| s != "HEADER");
    all.filter_map(|(s, k, t)| Some((handle_of(&t)?, held(s, k, t)))).filter(|(h, _)| Some(h) != seed_record.as_ref()).collect()
}

/// The handles whose record is not as it was in `before` (or is gone).
fn differing(before: &HashMap<String, Content>, after: &HashMap<String, Content>) -> Vec<String> {
    let mut out: Vec<String> = before.iter().filter(|(h, r)| after.get(*h) != Some(r)).map(|(h, r)| format!("{h} {} {}", r.0, r.1)).collect();
    out.sort();
    out
}

/// [`numbered`] without the record of handle `h`.
fn numbered_without(text: &str, h: &str) -> HashMap<String, Content> {
    let mut out = numbered(text);
    out.remove(h);
    out
}

/// No handle twice, and the header's next free handle above all of them.
fn assert_numbered(text: &str) {
    let dup: Vec<_> = handle_counts(text).into_iter().filter(|(_, n)| *n > 1).collect();
    assert!(dup.is_empty(), "duplicate handles {dup:?}");
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = lines.iter().position(|l| *l == "$HANDSEED").expect("$HANDSEED");
    let seed = u64::from_str_radix(lines[at + 2], 16).expect("seed");
    let above: Vec<_> = handle_counts(text).into_keys().filter(|h| u64::from_str_radix(h, 16).is_ok_and(|h| h >= seed)).collect();
    assert!(above.is_empty(), "handles {above:?} at or above $HANDSEED {seed:X}");
}

/// The fixture with a layer state, a shape-file linetype, an image and a 3D polyline: records the
/// model makes that have no name of their own.
fn with_unnamed_records() -> Drawing {
    let mut d = read_dxf(fixture().as_bytes()).expect("read");
    let state = LayerState::new("Plan", d.layers.clone(), "0");
    d.layer_states.push(state);
    d.linetypes.push(Linetype {
        name: "BATTING".into(),
        description: String::new(),
        pattern: vec![
            DashElement::dash(0.0001),
            DashElement { shape: Some(132), style: Some("ltypeshp.shx".into()), scale: 0.2, ..DashElement::dash(-0.3) },
        ],
    });
    let image = Image {
        u: Vec3::new(1.0, 0.0, 0.0),
        v: Vec3::new(0.0, 1.0, 0.0),
        size: Vec2::new(4.0, 3.0),
        path: "map.png".into(),
        name: "map".into(),
        ..Image::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Image(image)).expect("image");
    let points = vec![Vec3::ZERO, Vec3::new(1.0, 0.0, 2.0), Vec3::new(3.0, 1.0, 0.0)];
    d.add(&Space::Model, Common::default(), EntityKind::Polyline3d(Polyline3d { points, closed: false })).expect("polyline");
    d
}

/// A link in extended data to a record without a name (a sequence end, a vertex, a shape-file
/// style, an image's reactor) stays: the record keeps the handle the link has.
#[test]
fn links_to_records_without_a_name_stay() {
    let first = save(&with_unnamed_records());
    let handle = |kind: &str, wanted: &dyn Fn(&[Tag]) -> bool| {
        recs(&first).into_iter().find(|(_, k, t)| k == kind && wanted(t)).and_then(|(_, _, t)| handle_of(&t)).expect(kind)
    };
    let links = [
        handle("SEQEND", &|_| true),
        handle("VERTEX", &|_| true),
        handle("STYLE", &|t| val(t, 3).as_deref() == Some("ltypeshp.shx")),
        handle("IMAGEDEF_REACTOR", &|_| true),
    ];
    let mut d = read_dxf(first.as_bytes()).expect("reopen");
    let line = Handle::parse_hex("30C").expect("handle");
    let link = |h: &String| RawTag { code: 1005, value: h.clone() };
    d.modify_entity(line, |e| e.common.xdata.extend(links.iter().map(link))).expect("the LINE");
    // Saved, and saved again after a reopen.
    let second = save(&d);
    let third = save(&read_dxf(second.as_bytes()).expect("reopen"));
    for text in [second, third] {
        let written: Vec<String> = record(&text, "30C").iter().filter(|t| t.code == 1005).map(|t| t.str().trim().to_string()).collect();
        assert_eq!(written[1..], links, "after the link to layer WALLS");
        // The LINE gained the links.
        assert_eq!(differing(&numbered_without(&first, "30C"), &numbered_without(&text, "30C")), Vec::<String>::new());
    }
}

/// Saving CADCraft's own file again renumbers nothing: also the records its model makes under
/// extension dictionaries, shape-file styles, an image's reactor and a polyline's vertices.
#[test]
fn saving_again_renumbers_nothing() {
    let first = save(&with_unnamed_records());
    for kind in ["IMAGEDEF_REACTOR", "XRECORD", "VERTEX"] {
        assert!(recs(&first).iter().any(|r| r.1 == kind), "{kind}");
    }
    let second = save(&read_dxf(first.as_bytes()).expect("reopen"));
    assert_eq!(differing(&numbered(&first), &numbered(&second)), Vec::<String>::new());
    assert_numbered(&second);
    // Nor after objects are added, whatever that does to the next free handle.
    let mut d = read_dxf(first.as_bytes()).expect("reopen");
    for y in 0..40 {
        let line = Line { a: Vec3::new(0.0, f64::from(y), 0.0), b: Vec3::new(1.0, f64::from(y), 0.0) };
        d.add(&Space::Model, Common::default(), EntityKind::Line(line)).expect("line");
    }
    let third = save(&d);
    let now = numbered(&third);
    let changed = differing(&numbered(&first), &now);
    assert!(changed.is_empty(), "renumbered {changed:?}");
    assert_numbered(&third);
}

/// The list of the file's handles stops at a limit: what it doesn't hold gets new handles, and
/// none twice.
#[test]
fn a_part_of_the_handles_saves_correctly() {
    // As over the reader's limit: the file has more records than the drawing keeps handles for.
    let mut d = read_dxf(fixture().as_bytes()).expect("read");
    let mut kept = 0;
    std::sync::Arc::make_mut(&mut d.foreign).handles.retain(|_, role| {
        kept += 1;
        role.0 == "LAYER" || kept % 2 == 0
    });
    let out = save(&d);
    assert_eq!(find(&out, "LAYER", 2, "WALLS").as_deref(), Some("1A0"));
    assert_numbered(&out);
}

// DWG is written through the native bridge, which these targets lack.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn a_dwg_save_keeps_the_handles() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = read_dxf(fixture().as_bytes()).expect("read");
    let dwg = cadcraft_io::write(&d, "x.dwg").expect("dwg");
    let out = save(&cadcraft_io::read(&dwg, "x.dwg").expect("reopen"));
    for (kind, name, h) in [("LAYER", "WALLS", "1A0"), ("BLOCK_RECORD", "DOOR", "1A3"), ("BLOCK", "DOOR", "1A5"), ("ATTRIB", "TAG1", "308")] {
        assert_eq!(find(&out, kind, 2, name).as_deref(), Some(h), "{kind} {name}");
    }
    assert_numbered(&out);
}

/// A paper space's block record follows its layout, however the other program numbered the
/// `*Paper_Space` blocks.
#[test]
fn layouts_keep_their_block_records_whatever_their_numbering() {
    let mut d = Drawing::new_imperial();
    while d.layouts.len() < 2 {
        let n = u32::try_from(d.layouts.len()).expect("few layouts");
        d.layouts.push(Layout::new(&format!("Sheet{n}"), n + 1));
    }
    // As another program might number them: the first layout has `*Paper_Space0`.
    let swap = |line: &str| match line {
        "*Paper_Space" => "*Paper_Space0".to_string(),
        "*Paper_Space0" => "*Paper_Space".to_string(),
        other => other.to_string(),
    };
    let src: String = save(&d).lines().map(|l| swap(l) + "\n").collect();
    let block_of = |text: &str| -> Vec<(String, String)> {
        let mut out: Vec<_> = recs(text)
            .into_iter()
            .filter(|r| r.1 == "LAYOUT")
            .filter_map(|(_, _, t)| {
                let name = t.iter().rfind(|g| g.code == 1)?.str();
                Some((name, t.iter().rfind(|g| g.code == 330)?.str().trim().to_string()))
            })
            .collect();
        out.sort();
        out
    };
    let out = save(&read_dxf(src.as_bytes()).expect("read"));
    assert_eq!(block_of(&out), block_of(&src));
    assert_numbered(&out);
}

/// `src` with an XRECORD of another program per `(handle, text, link)`, listed in the named object
/// dictionary, whose group 340 is `link`.
fn with_notes(src: &str, notes: &[(String, String, String)]) -> String {
    let src = src.replace("\r\n", "\n");
    let root = recs(&src).into_iter().find(|(s, k, _)| s == "OBJECTS" && k == "DICTIONARY").and_then(|(_, _, t)| handle_of(&t)).expect("root");
    let entries: String = notes.iter().enumerate().map(|(i, (h, _, _))| format!("3\nACME_NOTE{i}\n350\n{h}\n")).collect();
    let records: String =
        notes.iter().map(|(h, text, link)| format!("0\nXRECORD\n5\n{h}\n330\n{root}\n100\nAcDbXrecord\n280\n1\n1\n{text}\n340\n{link}\n")).collect();
    let at = src.find("100\nAcDbDictionary\n").expect("the root dictionary") + "100\nAcDbDictionary\n".len();
    // The last section is OBJECTS: the records go before its end, whose `0` group starts a line.
    let end = src.rfind("ENDSEC").expect("the end of the objects");
    let end = src[..end].trim_end_matches('\n').rfind('\n').map_or(0, |n| n + 1);
    format!("{}{entries}{}{records}{}", &src[..at], &src[at..end], &src[end..])
}

/// Making the other layout the active one exchanges the written names `*Paper_Space` and
/// `*Paper_Space0`: a link in another program's object to either layout's block record still
/// names that layout's.
#[test]
fn switching_the_active_layout_keeps_links_to_each_paper_space() {
    let mut d = Drawing::new_imperial();
    while d.layouts.len() < 2 {
        let n = u32::try_from(d.layouts.len()).expect("few layouts");
        d.layouts.push(Layout::new(&format!("Sheet{n}"), n + 1));
    }
    let names: Vec<String> = d.layouts.iter().map(|l| l.name.clone()).collect();
    let src = save(&d);
    // The block record of each layout, as the layout's own record names it.
    let block_of = |text: &str, layout: &str| -> String {
        let layout_record = recs(text).into_iter().find(|(_, k, t)| k == "LAYOUT" && last(t, 1).as_deref() == Some(layout));
        last(&layout_record.expect("LAYOUT").2, 330).expect("its block record")
    };
    let layout_of = |text: &str, block_record: &str| -> String {
        let layout = recs(text).into_iter().find(|(_, k, t)| k == "LAYOUT" && last(t, 330).as_deref() == Some(block_record));
        last(&layout.expect("a layout of the record").2, 1).expect("its name")
    };
    // One note of another program per layout, naming the layout's block record.
    let notes: Vec<(String, String, String)> =
        names.iter().enumerate().map(|(i, n)| (format!("7A0{i}"), format!("note-{n}"), block_of(&src, n))).collect();
    let src = with_notes(&src, &notes);
    let linked = |text: &str| -> Vec<String> {
        names
            .iter()
            .map(|n| layout_of(text, &val(&record(text, &find(text, "XRECORD", 1, &format!("note-{n}")).expect("note")), 340).expect("link")))
            .collect()
    };
    assert_eq!(linked(&src), names);
    let mut d = read_dxf(src.as_bytes()).expect("read");
    for active in names.iter().rev() {
        d.active_layout = Some(active.clone());
        let out = save(&d);
        assert_eq!(linked(&out), names, "with {active} active");
        assert_numbered(&out);
    }
}

/// A clipped reference: the filter is read into the model and written again as a new object; a link
/// in another program's object to the filter or its dictionary still names them, and when the clip
/// is gone it names nothing.
#[test]
fn links_to_a_clip_filter_follow_it() {
    let mut d = Drawing::new_metric();
    let block = cadcraft_doc::Block::new("Plan");
    d.blocks.insert(block.name.clone(), std::sync::Arc::new(block));
    let clip = cadcraft_doc::ClipBoundary::new(vec![Vec2::new(-2.0, -1.0), Vec2::new(2.0, 1.0)]);
    let insert = cadcraft_doc::Insert { block: "Plan".into(), clip: Some(clip), ..cadcraft_doc::Insert::default() };
    let reference = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).expect("insert");
    let written = save(&d);
    let filter = recs(&written).into_iter().find(|r| r.1 == "SPATIAL_FILTER").and_then(|r| handle_of(&r.2)).expect("SPATIAL_FILTER");
    let dictionary = recs(&written)
        .into_iter()
        .find(|(_, k, t)| k == "DICTIONARY" && val(t, 3).as_deref() == Some("SPATIAL"))
        .and_then(|r| handle_of(&r.2))
        .expect("ACAD_FILTER");
    let src =
        with_notes(&written, &[("7A01".into(), "note-filter".into(), filter.clone()), ("7A02".into(), "note-dictionary".into(), dictionary.clone())]);
    let link = |text: &str, note: &str| val(&record(text, &find(text, "XRECORD", 1, note).expect("note")), 340).expect("link");
    let mut d = read_dxf(src.as_bytes()).expect("read");
    assert!(matches!(&d.entity(reference).expect("the reference").kind, EntityKind::Insert(i) if i.clip.is_some()), "the filter is modelled");
    // Unchanged, then saved again after a reopen.
    let first = save(&d);
    let second = save(&read_dxf(first.as_bytes()).expect("reopen"));
    for out in [first, second] {
        let (was, now) = ((&filter, &dictionary), (find(&out, "SPATIAL_FILTER", 100, "AcDbFilter"), find(&out, "DICTIONARY", 3, "SPATIAL")));
        assert_eq!((Some(was.0.clone()), Some(was.1.clone())), now, "the filter and its dictionary keep their handles");
        assert_eq!((link(&out, "note-filter"), link(&out, "note-dictionary")), (filter.clone(), dictionary.clone()));
        assert_numbered(&out);
    }
    // Deleted: nothing is named any more, and the links are cleared, not left to the next object.
    d.modify_entity(reference, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.clip = None;
        }
    })
    .expect("the reference");
    let out = save(&d);
    assert!(!recs(&out).iter().any(|r| r.1 == "SPATIAL_FILTER"), "no filter");
    assert_eq!((link(&out, "note-filter"), link(&out, "note-dictionary")), ("0".to_string(), "0".to_string()));
    assert_numbered(&out);
}

/// Extension dictionaries are listed by their key path; a file whose paths would take far more
/// room than the file itself keeps only part of them.
#[test]
fn long_dictionary_paths_stay_within_bounds() {
    let (long, count) = ("K".repeat(100_000), 1_500);
    let listed: String = (0..count).map(|n| format!("3\nk{n}\n360\n{:X}\n", 0x10_0000 + n)).collect();
    let src = format!(
        "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n5\n10\n102\n{{ACAD_XDICTIONARY\n360\n20\n102\n}}\n2\nWALLS\n70\n0\n0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\n20\n330\n10\n3\n{long}\n360\n30\n0\nDICTIONARY\n5\n30\n330\n20\n{listed}0\nENDSEC\n0\nEOF\n"
    );
    let d = read_dxf(src.as_bytes()).expect("read");
    let names: usize = d.foreign.handles.values().map(|(_, name)| name.len()).sum();
    assert!(names > long.len(), "the walk reached the second dictionary");
    assert!(names < long.len() * count / 2, "{names} bytes of names");
}
