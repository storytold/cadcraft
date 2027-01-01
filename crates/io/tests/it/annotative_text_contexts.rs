//! Annotative text, MText and dimensions survive a save with their annotation scales: each is
//! written at its default scale with AutoCAD's `AcadAnnotative` xdata and one annotation scale
//! context per scale (a dimension's naming its geometry block at that scale), and read back from
//! the contexts at paper size. Without them AutoCAD shows the objects at one size at every scale,
//! and CADCraft read them as plain objects at the default scale's size.
//!
//! The fixture is synthetic: a TEXT (right-justified), an MTEXT and an aligned DIMENSION, each
//! annotative at 1:2 (default) and 1:10, in AutoCAD's layout of the records.

use cadcraft_doc::{AnnoScale, Common, DimKind, Dimension, Drawing, EntityKind, HAlign, Handle, Space, Text, VAlign};
use cadcraft_geom::Vec3;

const FIXTURE: &str = "
0 SECTION
2 HEADER
9 $ACADVER
1 AC1032
9 $CANNOSCALE
1 1:2
0 ENDSEC
0 SECTION
2 ENTITIES
0 TEXT
5 30
102 {ACAD_XDICTIONARY
360 31
102 }
330 1F
100 AcDbEntity
8 0
100 AcDbText
10 16
20 0
30 0
40 2.5
1 RIGHT
72 2
11 30
21 0
31 0
100 AcDbText
1001 AcadAnnotative
1000 AnnotativeData
1002 {
1070 1
1070 1
1002 }
0 MTEXT
5 40
102 {ACAD_XDICTIONARY
360 41
102 }
330 1F
100 AcDbEntity
8 0
100 AcDbMText
10 0
20 10
30 0
40 2.5
41 20
71 1
72 5
1 Multi
1001 AcadAnnotative
1000 AnnotativeData
1002 {
1070 1
1070 1
1002 }
0 DIMENSION
5 50
102 {ACAD_XDICTIONARY
360 51
102 }
330 1F
100 AcDbEntity
8 0
100 AcDbDimension
2 *D1
10 10
20 25
30 0
11 5
21 25
31 0
70 33
3 Standard
100 AcDbAlignedDimension
13 0
23 20
33 0
14 10
24 20
34 0
1001 AcadAnnotative
1000 AnnotativeData
1002 {
1070 1
1070 1
1002 }
0 ENDSEC
0 SECTION
2 OBJECTS
0 DICTIONARY
5 C
330 0
100 AcDbDictionary
281 1
3 ACAD_SCALELIST
350 10
0 DICTIONARY
5 10
330 C
100 AcDbDictionary
281 1
3 A0
350 11
3 A1
350 12
3 A2
350 13
0 SCALE
5 11
330 10
100 AcDbScale
70 0
300 1:1
140 1
141 1
290 1
0 SCALE
5 12
330 10
100 AcDbScale
70 0
300 1:2
140 1
141 2
290 0
0 SCALE
5 13
330 10
100 AcDbScale
70 0
300 1:10
140 1
141 10
290 0
0 DICTIONARY
5 31
330 30
100 AcDbDictionary
280 1
281 1
3 AcDbContextDataManager
360 32
0 DICTIONARY
5 32
330 31
100 AcDbDictionary
281 1
3 ACDB_ANNOTATIONSCALES
350 33
0 DICTIONARY
5 33
330 32
100 AcDbDictionary
281 1
3 *A1
350 34
3 *A2
350 35
0 ACDB_TEXTOBJECTCONTEXTDATA_CLASS
5 34
330 33
100 AcDbObjectContextData
70 4
290 1
100 AcDbAnnotScaleObjectContextData
340 12
70 2
50 0
10 16
20 0
11 30
21 0
0 ACDB_TEXTOBJECTCONTEXTDATA_CLASS
5 35
330 33
100 AcDbObjectContextData
70 4
290 0
100 AcDbAnnotScaleObjectContextData
340 13
70 2
50 0
10 -40
20 0
11 30
21 0
0 DICTIONARY
5 41
330 40
100 AcDbDictionary
280 1
281 1
3 AcDbContextDataManager
360 42
0 DICTIONARY
5 42
330 41
100 AcDbDictionary
281 1
3 ACDB_ANNOTATIONSCALES
350 43
0 DICTIONARY
5 43
330 42
100 AcDbDictionary
281 1
3 *A1
350 44
3 *A2
350 45
0 ACDB_MTEXTOBJECTCONTEXTDATA_CLASS
5 44
330 43
100 AcDbObjectContextData
70 4
290 1
100 AcDbAnnotScaleObjectContextData
340 12
70 1
10 1
20 0
30 0
11 0
21 10
31 0
40 20
41 0
42 8.75
43 2.5
71 0
0 ACDB_MTEXTOBJECTCONTEXTDATA_CLASS
5 45
330 43
100 AcDbObjectContextData
70 4
290 0
100 AcDbAnnotScaleObjectContextData
340 13
70 1
10 1
20 0
30 0
11 0
21 10
31 0
40 100
41 0
42 43.75
43 12.5
71 0
0 DICTIONARY
5 51
330 50
100 AcDbDictionary
280 1
281 1
3 AcDbContextDataManager
360 52
0 DICTIONARY
5 52
330 51
100 AcDbDictionary
281 1
3 ACDB_ANNOTATIONSCALES
350 53
0 DICTIONARY
5 53
330 52
100 AcDbDictionary
281 1
3 *A1
350 54
3 *A2
350 55
0 ACDB_ALDIMOBJECTCONTEXTDATA_CLASS
5 54
330 53
100 AcDbObjectContextData
70 4
290 1
100 AcDbAnnotScaleObjectContextData
340 12
100 AcDbDimensionObjectContextData
2 *D1
293 0
10 5
20 25
294 1
140 0
100 AcDbAlignedDimensionObjectContextData
11 10
21 25
31 0
0 ACDB_ALDIMOBJECTCONTEXTDATA_CLASS
5 55
330 53
100 AcDbObjectContextData
70 4
290 0
100 AcDbAnnotScaleObjectContextData
340 13
100 AcDbDimensionObjectContextData
2 *D2
293 0
10 5
20 25
294 1
140 0
100 AcDbAlignedDimensionObjectContextData
11 10
21 25
31 0
0 ENDSEC
0 EOF
";

fn dxf(src: &str) -> String {
    src.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (code, value) = l.split_once(' ').unwrap_or((l, ""));
            format!("{code}\n{value}\n")
        })
        .collect()
}

type Rec = (String, Vec<(i32, String)>);

/// A written file's records: (type, groups).
fn records(text: &str) -> Vec<Rec> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out: Vec<Rec> = Vec::new();
    for pair in lines.chunks(2) {
        let (Some(code), Some(value)) = (pair.first().and_then(|c| c.parse::<i32>().ok()), pair.get(1)) else { continue };
        if code == 0 {
            out.push((value.to_string(), Vec::new()));
        } else if let Some((_, tags)) = out.last_mut() {
            tags.push((code, value.to_string()));
        }
    }
    out
}

fn get(tags: &[(i32, String)], code: i32) -> Option<&str> {
    tags.iter().find(|(c, _)| *c == code).map(|(_, v)| v.as_str())
}

fn num(tags: &[(i32, String)], code: i32) -> f64 {
    get(tags, code).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(f64::NAN)
}

/// A written context: (class, scale name, default, groups after the scale).
struct Ctx {
    class: String,
    scale: String,
    default: bool,
    tags: Vec<(i32, String)>,
}

/// The contexts written for the object with handle `owner` (through its extension dictionary,
/// context manager and dictionary of contexts).
fn contexts_of(text: &str, owner: &str) -> Vec<Ctx> {
    let recs = records(text);
    let by_handle: std::collections::HashMap<&str, &Rec> = recs.iter().filter_map(|r| Some((get(&r.1, 5)?, r))).collect();
    let scales: std::collections::HashMap<&str, &str> =
        recs.iter().filter(|(k, _)| k == "SCALE").filter_map(|(_, t)| Some((get(t, 5)?, get(t, 300)?))).collect();
    let entry = |h: &str, key: &str| -> Option<String> {
        let t = &by_handle.get(h)?.1;
        let i = t.iter().position(|(c, v)| *c == 3 && v.eq_ignore_ascii_case(key))?;
        t.get(i + 1).map(|(_, v)| v.clone())
    };
    let Some(ent) = by_handle.get(owner) else { return Vec::new() };
    let xd = ent.1.iter().skip_while(|(c, v)| !(*c == 102 && v == "{ACAD_XDICTIONARY")).nth(1).map(|(_, v)| v.clone());
    let Some(dict) = xd.and_then(|x| entry(&x, "AcDbContextDataManager")).and_then(|m| entry(&m, "ACDB_ANNOTATIONSCALES")) else {
        return Vec::new();
    };
    let Some(d) = by_handle.get(dict.as_str()) else { return Vec::new() };
    d.1.iter()
        .filter(|(c, _)| *c == 350)
        .filter_map(|(_, h)| by_handle.get(h.as_str()))
        .map(|(class, t)| {
            let at = t.iter().position(|(c, _)| *c == 340).unwrap_or(0);
            Ctx {
                class: class.clone(),
                scale: get(t, 340).and_then(|h| scales.get(h)).map_or("?", |s| s).to_string(),
                default: get(t, 290) == Some("1"),
                tags: t.get(at + 1..).unwrap_or(&[]).to_vec(),
            }
        })
        .collect()
}

fn names(d: &Drawing, h: &str) -> Vec<String> {
    d.entity(Handle::parse_hex(h).unwrap()).unwrap().common.anno_scales.iter().map(|s| s.name.clone()).collect()
}

fn read() -> Drawing {
    cadcraft_io::read_dxf(dxf(FIXTURE).as_bytes()).unwrap()
}

fn save(d: &Drawing) -> String {
    String::from_utf8(cadcraft_io::write(d, "x.dxf").unwrap()).unwrap()
}

#[test]
fn contexts_make_text_mtext_and_dimensions_annotative_at_paper_size() {
    let d = read();
    for h in ["30", "40", "50"] {
        assert_eq!(names(&d, h), ["1:2", "1:10"], "{h}");
    }
    let Some(EntityKind::Text(t)) = d.entity(Handle(0x30)).map(|e| &e.kind) else { panic!("text") };
    // 2.5 at 1:2: 1.25 on paper. The start point moves with the size about the alignment point.
    assert!((t.height - 1.25).abs() < 1e-12, "{}", t.height);
    assert!((t.insert.x - 23.0).abs() < 1e-12, "{:?}", t.insert);
    let Some(EntityKind::MText(m)) = d.entity(Handle(0x40)).map(|e| &e.kind) else { panic!("mtext") };
    assert!((m.height - 1.25).abs() < 1e-12 && (m.width - 10.0).abs() < 1e-12, "{} {}", m.height, m.width);
}

#[test]
fn each_object_is_written_at_its_default_scale_with_a_context_per_scale() {
    let text = save(&read());
    let recs = records(&text);
    let ent = |h: &str| recs.iter().find(|(_, t)| get(t, 5) == Some(h)).unwrap();
    // The current scale (1:2) is the default: the groups are at its size.
    assert_eq!(num(&ent("30").1, 40), 2.5);
    assert_eq!(num(&ent("40").1, 40), 2.5);
    assert_eq!(num(&ent("40").1, 41), 20.0);
    for h in ["30", "40", "50"] {
        assert!(ent(h).1.iter().any(|(c, v)| *c == 1001 && v == "AcadAnnotative"), "{h}");
        let ctx = contexts_of(&text, h);
        let got: Vec<(&str, bool)> = ctx.iter().map(|c| (c.scale.as_str(), c.default)).collect();
        assert_eq!(got, [("1:2", true), ("1:10", false)], "{h}");
    }
    let text_ctx = contexts_of(&text, "30");
    assert!(text_ctx.iter().all(|c| c.class == "ACDB_TEXTOBJECTCONTEXTDATA_CLASS"));
    // Right-justified: the alignment point stays, the start point moves with the size.
    let starts: Vec<(f64, f64)> = text_ctx.iter().map(|c| (num(&c.tags, 10), num(&c.tags, 11))).collect();
    assert_eq!(starts, [(16.0, 30.0), (-40.0, 30.0)]);
    let widths: Vec<f64> = contexts_of(&text, "40").iter().map(|c| num(&c.tags, 40)).collect();
    assert_eq!(widths, [20.0, 100.0]);
    // A dimension's contexts name its geometry block at each scale; the default one is its own.
    let dim = contexts_of(&text, "50");
    assert!(dim.iter().all(|c| c.class == "ACDB_ALDIMOBJECTCONTEXTDATA_CLASS"));
    let blocks: Vec<String> = dim.iter().map(|c| get(&c.tags, 2).unwrap().to_string()).collect();
    assert_eq!(get(&ent("50").1, 2), Some(blocks[0].as_str()));
    let text_height = |block: &str| {
        let start = recs.iter().position(|(k, t)| k == "BLOCK" && get(t, 2) == Some(block)).unwrap();
        let end = start + recs[start..].iter().position(|(k, _)| k == "ENDBLK").unwrap();
        recs[start..end].iter().find(|(k, _)| k == "MTEXT").map(|(_, t)| num(t, 40)).unwrap()
    };
    let (h2, h10) = (text_height(&blocks[0]), text_height(&blocks[1]));
    assert!((h10 / h2 - 5.0).abs() < 1e-9, "{h2} {h10}");
    // Only the dimension has blocks per scale: no empty `*D` block for the text or the MText.
    let d_blocks: Vec<&str> = recs.iter().filter(|(k, _)| k == "BLOCK").filter_map(|(_, t)| get(t, 2)).filter(|n| n.starts_with("*D")).collect();
    assert_eq!(d_blocks.len(), 2, "{d_blocks:?}");
    for name in &d_blocks {
        let start = recs.iter().position(|(k, t)| k == "BLOCK" && get(t, 2) == Some(name)).unwrap();
        assert_ne!(recs.get(start + 1).map(|(k, _)| k.as_str()), Some("ENDBLK"), "{name} is empty");
    }
    // Each context class is declared.
    for class in ["ACDB_TEXTOBJECTCONTEXTDATA_CLASS", "ACDB_MTEXTOBJECTCONTEXTDATA_CLASS", "ACDB_ALDIMOBJECTCONTEXTDATA_CLASS"] {
        assert!(recs.iter().any(|(k, t)| k == "CLASS" && get(t, 1) == Some(class)), "{class}");
    }
}

#[test]
fn a_saved_drawing_reads_back_the_same() {
    let d = read();
    let back = cadcraft_io::read_dxf(save(&d).as_bytes()).unwrap();
    for h in ["30", "40", "50"] {
        let (a, b) = (d.entity(Handle::parse_hex(h).unwrap()).unwrap(), back.entity(Handle::parse_hex(h).unwrap()).unwrap());
        assert_eq!(a.common.anno_scales, b.common.anno_scales, "{h}");
        // A justified text's start point is worked out from its alignment point on save, as
        // AutoCAD does; the rest reads back as it was.
        let mut kind = a.kind.clone();
        if let (EntityKind::Text(t), EntityKind::Text(u)) = (&mut kind, &b.kind)
            && t.align_pt.is_some()
        {
            t.insert = u.insert;
        }
        if !matches!(a.kind, EntityKind::Dimension(_)) {
            assert_eq!(kind, b.kind, "{h}");
        }
    }
    // Saved again, it reads back exactly.
    let again = cadcraft_io::read_dxf(save(&back).as_bytes()).unwrap();
    for h in ["30", "40"] {
        let h = Handle::parse_hex(h).unwrap();
        assert_eq!(back.entity(h).unwrap().kind, again.entity(h).unwrap().kind);
    }
    // Saved again, the file is the same: nothing piles up.
    assert_eq!(contexts_of(&save(&back), "30").len(), 2);
}

/// A drawing made in CADCraft: text and a dimension at 1:1 and 1:50, 1:50 current.
fn made() -> Drawing {
    let mut d = Drawing::default();
    d.header.set_str("CANNOSCALE", "1:50");
    let scales = vec![AnnoScale::new("1:1", 1.0, 1.0), AnnoScale::new("1:50", 1.0, 50.0)];
    let common = Common { anno_scales: scales.clone(), ..Common::default() };
    let t = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 2.5,
        value: "NOTE".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    d.add(&Space::Model, common.clone(), EntityKind::Text(t)).unwrap();
    let dm = Dimension {
        kind: DimKind::Aligned,
        defpt: Vec3::new(100.0, 20.0, 0.0),
        text_mid: Vec3::new(50.0, 20.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(100.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 100.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        insertion_point: Vec3::ZERO,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
    };
    d.add(&Space::Model, common, EntityKind::Dimension(dm)).unwrap();
    d
}

#[test]
fn objects_made_in_cadcraft_get_contexts_and_read_back() {
    let d = made();
    let text = save(&d);
    let recs = records(&text);
    let handles: Vec<String> = d.model.iter().map(|e| e.handle.hex()).collect();
    let t = recs.iter().find(|(_, t)| get(t, 5) == Some(handles[0].as_str())).unwrap();
    // Written at 1:50, the current scale: 2.5 on paper is 125.
    assert_eq!(num(&t.1, 40), 125.0);
    for h in &handles {
        let got: Vec<(String, bool)> = contexts_of(&text, h).into_iter().map(|c| (c.scale, c.default)).collect();
        assert_eq!(got, [("1:1".to_string(), false), ("1:50".to_string(), true)], "{h}");
    }
    let back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    for (a, b) in d.model.iter().zip(back.model.iter()) {
        assert_eq!(a.common.anno_scales, b.common.anno_scales);
    }
    let Some(EntityKind::Text(t)) = back.model.iter().next().map(|e| &e.kind) else { panic!("text") };
    assert!((t.height - 2.5).abs() < 1e-9, "{}", t.height);
}

#[test]
fn a_scale_missing_from_the_list_is_added_to_it() {
    let mut d = made();
    d.scales.retain(|s| s.name != "1:50");
    let text = save(&d);
    assert!(records(&text).iter().any(|(k, t)| k == "SCALE" && get(t, 300) == Some("1:50")));
    let h = d.model.iter().next().unwrap().handle.hex();
    assert_eq!(contexts_of(&text, &h).len(), 2);
}

#[test]
fn files_older_than_annotation_scaling_keep_cadcraft_s_record() {
    let d = made();
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2004), binary: false };
    let bytes = cadcraft_io::write_with(&d, "x.dxf", &opts).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("OBJECTCONTEXTDATA"));
    let back = cadcraft_io::read_dxf(&bytes).unwrap();
    for (a, b) in d.model.iter().zip(back.model.iter()) {
        assert_eq!(a.common.anno_scales, b.common.anno_scales);
        if let (EntityKind::Text(x), EntityKind::Text(y)) = (&a.kind, &b.kind) {
            assert_eq!(x.height, y.height);
        }
    }
}

#[test]
fn a_dimension_s_associativity_and_contexts_share_its_dictionary() {
    let mut d = made();
    let line =
        d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(100.0, 0.0, 0.0) })).unwrap();
    let dim = d.model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    d.modify_entity(dim, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.assoc = vec![
                cadcraft_doc::DimAssoc { point: "p13".into(), handle: line, snap: cadcraft_doc::AssocSnap::Start },
                cadcraft_doc::DimAssoc { point: "p14".into(), handle: line, snap: cadcraft_doc::AssocSnap::End },
            ];
        }
    })
    .unwrap();
    let text = save(&d);
    let recs = records(&text);
    let ent = recs.iter().find(|(k, t)| k == "DIMENSION" && get(t, 5) == Some(dim.hex().as_str())).unwrap();
    let xdicts = ent.1.iter().filter(|(c, v)| *c == 102 && v == "{ACAD_XDICTIONARY").count();
    assert_eq!(xdicts, 1);
    assert_eq!(contexts_of(&text, &dim.hex()).len(), 2);
    let xd = ent.1.iter().skip_while(|(c, v)| !(*c == 102 && v == "{ACAD_XDICTIONARY")).nth(1).unwrap().1.clone();
    let dict = recs.iter().find(|(_, t)| get(t, 5) == Some(xd.as_str())).unwrap();
    assert!(dict.1.iter().any(|(c, v)| *c == 3 && v == "ACAD_DIMASSOC"));
}

#[test]
fn hostile_contexts_do_not_panic() {
    // Contexts naming no scale, a scale of zero, a missing dictionary and a cycle.
    let src = dxf(FIXTURE)
        .replace("340\n13\n", "340\n99\n")
        .replace("141\n2\n", "141\n0\n")
        .replace("360\n42\n", "360\n41\n")
        .replace("350\n53\n", "350\n51\n");
    let d = cadcraft_io::read_dxf(src.as_bytes()).unwrap();
    for h in ["30", "40", "50"] {
        let n = names(&d, h);
        assert!(n.len() <= 1, "{h}: {n:?}");
    }
    // Saved and opened again: the same scales, every context naming a written SCALE.
    let text = save(&d);
    let back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    for h in ["30", "40", "50"] {
        assert_eq!(names(&back, h), names(&d, h), "{h}");
        for c in contexts_of(&text, h) {
            assert_ne!(c.scale, "?", "{h}: a context names a missing SCALE");
        }
    }
}

/// The DWG formats with annotation scale contexts.
#[cfg(not(target_arch = "wasm32"))]
const DWG_WITH_CONTEXTS: [cadcraft_io::Version; 4] =
    [cadcraft_io::Version::R2007, cadcraft_io::Version::R2010, cadcraft_io::Version::R2013, cadcraft_io::Version::R2018];

/// `d` saved as a DWG of `version`.
#[cfg(not(target_arch = "wasm32"))]
fn save_dwg(d: &Drawing, version: cadcraft_io::Version) -> Vec<u8> {
    cadcraft_io::dwg_worker::allow_in_process();
    cadcraft_io::write_with(d, "x.dwg", &cadcraft_io::SaveOptions { version: Some(version), binary: false }).unwrap()
}

/// The contexts of the object `h` in the DWG `dwg` say what a DXF of `d` says: the same scales,
/// default, and values of each group. A DWG's may go on with a leader line's own default ones, and
/// a multileader's attachment directions (271-273) and word break (295) are only in the 2010 and
/// 2013 formats and later.
#[cfg(not(target_arch = "wasm32"))]
fn assert_dwg_contexts_as_in_dxf(d: &Drawing, dwg: &[u8], h: &str) {
    let text = String::from_utf8_lossy(&craft_dwg::dwg_to_dxf(dwg).unwrap()).into_owned();
    let (want, got) = (contexts_of(&save(d), h), contexts_of(&text, h));
    let head = |c: &Ctx| (c.class.clone(), c.scale.clone(), c.default);
    assert!(!want.is_empty(), "{h}");
    assert_eq!(got.iter().map(head).collect::<Vec<_>>(), want.iter().map(head).collect::<Vec<_>>(), "{h}");
    for (w, g) in want.iter().zip(&got) {
        let codes: std::collections::BTreeSet<i32> =
            w.tags.iter().map(|t| t.0).filter(|c| (10..300).contains(c) && !matches!(c, 100 | 271..=273 | 295)).collect();
        for code in codes {
            let values = |c: &Ctx| -> Vec<f64> { c.tags.iter().filter(|t| t.0 == code).map(|t| t.1.parse().unwrap_or(f64::NAN)).collect() };
            let (a, b) = (values(w), values(g));
            let same = a.len() <= b.len() && a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9);
            assert!(same, "{h} at {}: group {code} is {b:?}, not {a:?}", w.scale);
        }
    }
}

/// A DWG keeps the objects' annotation scale contexts as a DXF does, so AutoCAD shows each object
/// at its scales (#2499), and the scales and paper sizes read back once: not again from
/// CADCraft's own record.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn text_mtext_and_dimensions_keep_their_contexts_through_dwg() {
    let mut d = read();
    d.modify_entity(Handle(0x30), |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            t.rotation = 30f64.to_radians();
        }
    })
    .unwrap();
    for version in DWG_WITH_CONTEXTS {
        let dwg = save_dwg(&d, version);
        for h in ["30", "40", "50"] {
            assert_dwg_contexts_as_in_dxf(&d, &dwg, h);
        }
        let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
        for h in ["30", "40", "50"] {
            assert_eq!(names(&back, h), ["1:2", "1:10"], "{h}");
            assert!(back.entity(Handle::parse_hex(h).unwrap()).unwrap().common.anno_moves.is_empty(), "{h}");
        }
        let EntityKind::Text(t) = &back.entity(Handle(0x30)).unwrap().kind else { panic!("text") };
        assert!((t.height - 1.25).abs() < 1e-9 && (t.rotation.to_degrees() - 30.0).abs() < 1e-9, "{t:?}");
        // Each of the dimension's contexts names a `*D` block the DWG has.
        let recs = records(&String::from_utf8_lossy(&craft_dwg::dwg_to_dxf(&dwg).unwrap()));
        let dims: Vec<&str> = recs.iter().filter(|(k, _)| k == "ACDB_ALDIMOBJECTCONTEXTDATA_CLASS").filter_map(|(_, t)| get(t, 2)).collect();
        assert_eq!(dims.len(), 2);
        assert!(dims[0] != dims[1] && dims.iter().all(|n| recs.iter().any(|(k, t)| k == "BLOCK" && get(t, 2) == Some(n))), "{dims:?}");
    }
}

/// A DWG older than the contexts (AutoCAD 2004's format) has none; CADCraft's own record brings
/// the scales back.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_dwg_older_than_annotation_scaling_keeps_cadcraft_s_record() {
    let d = read();
    let dwg = save_dwg(&d, cadcraft_io::Version::R2004);
    let recs = records(&String::from_utf8_lossy(&craft_dwg::dwg_to_dxf(&dwg).unwrap()));
    assert!(!recs.iter().any(|(k, _)| k.ends_with("OBJECTCONTEXTDATA_CLASS")));
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    for h in ["30", "40", "50"] {
        assert_eq!(names(&back, h), ["1:2", "1:10"], "{h}");
    }
}

/// A drawing made in CADCraft with an annotative multileader (text 2.5 on paper, 1:1 and 1:10,
/// 1:10 current).
fn with_mleader() -> (Drawing, Handle) {
    let mut d = Drawing::default();
    d.header.set_str("CANNOSCALE", "1:10");
    let common = Common { anno_scales: vec![AnnoScale::new("1:1", 1.0, 1.0), AnnoScale::new("1:10", 1.0, 10.0)], ..Common::default() };
    let text = cadcraft_doc::MText {
        insert: Vec3::new(10.5, 10.1, 0.0),
        height: 2.5,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "Note".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    let m = cadcraft_doc::MLeader {
        leaders: vec![vec![Vec3::ZERO]],
        landing: Vec3::new(10.0, 10.0, 0.0),
        dogleg: 0.36,
        text: Some(text),
        style: "Standard".into(),
        arrow_size: 0.18,
        spline: false,
        block: None,
    };
    let h = d.add(&Space::Model, common, EntityKind::MLeader(m)).unwrap();
    (d, h)
}

#[test]
fn a_multileader_gets_its_context_data_at_each_scale() {
    let (d, h) = with_mleader();
    let text = save(&d);
    let recs = records(&text);
    let ent = recs.iter().find(|(k, t)| k == "MULTILEADER" && get(t, 5) == Some(h.hex().as_str())).unwrap();
    assert!(ent.1.iter().any(|(c, v)| *c == 1001 && v == "AcadAnnotative"));
    // The entity is at 1:10, the current scale: overall scale 10 and text 25.
    assert_eq!(num(&ent.1, 40), 10.0);
    assert_eq!(num(&ent.1, 41), 25.0);
    let ctx = contexts_of(&text, &h.hex());
    let got: Vec<(&str, bool, &str)> = ctx.iter().map(|c| (c.scale.as_str(), c.default, c.class.as_str())).collect();
    assert_eq!(got, [("1:1", false, "ACDB_MLEADEROBJECTCONTEXTDATA_CLASS"), ("1:10", true, "ACDB_MLEADEROBJECTCONTEXTDATA_CLASS")]);
    for (c, f) in ctx.iter().zip([1.0, 10.0]) {
        // AutoCAD's layout: the context groups straight after the scale, no braces of their own.
        assert_eq!(c.tags.first().map(|t| t.0), Some(40), "{:?}", c.tags);
        assert!(c.tags.iter().all(|(code, v)| !(*code == 300 && v.starts_with("CONTEXT_DATA")) && *code != 301));
        assert_eq!(num(&c.tags, 40), f);
        assert!((num(&c.tags, 41) - 2.5 * f).abs() < 1e-9);
        assert!((num(&c.tags, 140) - 0.18 * f).abs() < 1e-9);
        // The text keeps its place about the landing, at the scale's size.
        assert!((num(&c.tags, 12) - (10.0 + 0.5 * f)).abs() < 1e-9 && (num(&c.tags, 22) - (10.0 + 0.1 * f)).abs() < 1e-9);
    }
    // A multileader has no block per scale (only dimensions do).
    assert!(!recs.iter().any(|(k, t)| k == "BLOCK" && get(t, 2).is_some_and(|n| n.starts_with("*D"))));
    let back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let (a, b) = (d.entity(h).unwrap(), back.entity(h).unwrap());
    assert_eq!(a.common.anno_scales, b.common.anno_scales);
    let (EntityKind::MLeader(x), EntityKind::MLeader(y)) = (&a.kind, &b.kind) else { panic!("multileader") };
    let (tx, ty) = (x.text.as_ref().unwrap(), y.text.as_ref().unwrap());
    assert!((tx.height - ty.height).abs() < 1e-9 && (tx.insert - ty.insert).len() < 1e-9, "{ty:?}");
    assert!((x.arrow_size - y.arrow_size).abs() < 1e-9 && (x.dogleg - y.dogleg).abs() < 1e-9, "{y:?}");
}

/// A multileader's contexts, each with its whole content at its scale, survive a DWG, and it
/// reads back at its paper size.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_multileader_keeps_its_contexts_through_dwg() {
    let (d, h) = with_mleader();
    for version in DWG_WITH_CONTEXTS {
        let dwg = save_dwg(&d, version);
        assert_dwg_contexts_as_in_dxf(&d, &dwg, &h.hex());
        let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
        let e = back.entity(h).unwrap();
        assert_eq!(names(&back, &h.hex()), ["1:1", "1:10"]);
        assert!(e.common.anno_moves.is_empty(), "{:?}", e.common.anno_moves);
        let EntityKind::MLeader(m) = &e.kind else { panic!("multileader") };
        assert!((m.text.as_ref().unwrap().height - 2.5).abs() < 1e-9, "{m:?}");
    }
}

/// The fixture with AutoCAD's variable dictionary naming 1:10 as the current annotation scale.
fn with_current_scale() -> String {
    dxf(FIXTURE)
        .replace("3\nACAD_SCALELIST\n350\n10\n", "3\nACAD_SCALELIST\n350\n10\n3\nAcDbVariableDictionary\n350\n60\n")
        .replace(
            "0\nENDSEC\n0\nEOF\n",
            "0\nDICTIONARY\n5\n60\n330\nC\n100\nAcDbDictionary\n281\n1\n3\nCANNOSCALE\n350\n61\n0\nDICTIONARYVAR\n5\n61\n330\n60\n100\nDictionaryVariables\n280\n0\n1\n1:10\n0\nENDSEC\n0\nEOF\n",
        )
}

#[test]
fn the_current_scale_is_autocad_s_and_saving_keeps_it_current() {
    let mut d = cadcraft_io::read_dxf(with_current_scale().as_bytes()).unwrap();
    assert_eq!(d.header.str("CANNOSCALE", ""), "1:10");
    // Written at the current scale: the 1:10 context is the default one.
    let text = save(&d);
    let got: Vec<(String, bool)> = contexts_of(&text, "30").into_iter().map(|c| (c.scale, c.default)).collect();
    assert_eq!(got, [("1:2".to_string(), false), ("1:10".to_string(), true)]);
    // Changed in CADCraft, AutoCAD's variable says so too.
    d.header.set_str("CANNOSCALE", "1:2");
    let recs = records(&save(&d));
    let var = recs.iter().find(|(k, _)| k == "DICTIONARYVAR").unwrap();
    assert_eq!(get(&var.1, 1), Some("1:2"));
    assert_eq!(recs.iter().filter(|(k, _)| k == "DICTIONARYVAR").count(), 1);
    // Naming no scale of the drawing's, it is the 1:1 the contexts are written at.
    d.header.set_str("CANNOSCALE", "1:999");
    let recs = records(&save(&d));
    let var = recs.iter().find(|(k, _)| k == "DICTIONARYVAR").unwrap();
    assert_eq!(get(&var.1, 1), Some("1:1"));
}

/// One record that the current table style and another variable both name belongs to neither of
/// them alone: saving leaves its value as it was, and the annotation scale's own record is still
/// brought up to date.
#[test]
fn a_record_shared_with_the_table_style_is_left_as_it_was() {
    let src = with_current_scale()
        .replace("3\nCANNOSCALE\n350\n61\n", "3\nCANNOSCALE\n350\n61\n3\nCTABLESTYLE\n350\n62\n3\nCMLEADERSTYLE\n350\n62\n")
        .replace("0\nENDSEC\n0\nEOF\n", "0\nDICTIONARYVAR\n5\n62\n330\n60\n100\nDictionaryVariables\n280\n0\n1\nCallout\n0\nENDSEC\n0\nEOF\n");
    let mut d = cadcraft_io::read_dxf(src.as_bytes()).unwrap();
    d.header.set_str("CANNOSCALE", "1:2");
    let recs = records(&save(&d));
    let vars: Vec<&str> = recs.iter().filter(|(k, _)| k == "DICTIONARYVAR").filter_map(|(_, t)| get(t, 1)).collect();
    assert_eq!(vars.len(), 2, "{vars:?}");
    assert!(vars.contains(&"1:2") && vars.contains(&"Callout"), "{vars:?}");

    // Another current table style gets a record of its own; the shared one stays.
    d.table_styles.push(cadcraft_doc::TableStyle { name: "Doors".into(), ..Default::default() });
    d.header.set_str("CTABLESTYLE", "Doors");
    let saved = save(&d);
    assert_eq!(cadcraft_io::read_dxf(saved.as_bytes()).unwrap().header.str("CTABLESTYLE", ""), "Doors");
    assert!(records(&saved).iter().any(|(k, t)| k == "DICTIONARYVAR" && get(t, 1) == Some("Callout")));
}

/// A DWG opens at the annotation scale it was saved at, in AutoCAD too: its variable dictionary
/// names it, whether the drawing had one, one from before annotation scales, or none.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_dwg_keeps_the_current_annotation_scale() {
    use cadcraft_io::Version;
    let imported = cadcraft_io::read_dxf(with_current_scale().as_bytes()).unwrap();
    let older = with_current_scale().replace("CANNOSCALE\n350", "HIDETEXT\n350").replace("1\n1:10\n0\nENDSEC", "1\n1\n0\nENDSEC");
    let older = cadcraft_io::read_dxf(older.as_bytes()).unwrap();
    for (mut d, scale) in [(Drawing::new_metric(), "1:50"), (imported, "1:2"), (older, "1:10")] {
        d.header.set_str("CANNOSCALE", scale);
        for version in [Version::R2000, Version::R2004, Version::R2007, Version::R2010, Version::R2013, Version::R2018] {
            let dwg = save_dwg(&d, version);
            let recs = records(&String::from_utf8_lossy(&craft_dwg::dwg_to_dxf(&dwg).unwrap()));
            let vars = recs.iter().find_map(|(_, t)| t.iter().skip_while(|(c, v)| !(*c == 3 && v == "CANNOSCALE")).nth(1)).unwrap();
            let var = recs.iter().find(|(k, t)| k == "DICTIONARYVAR" && get(t, 5) == Some(vars.1.as_str())).unwrap();
            assert_eq!(get(&var.1, 1), Some(scale), "{version:?}");
            assert_eq!(cadcraft_io::read(&dwg, "x.dwg").unwrap().header.str("CANNOSCALE", ""), scale, "{version:?}");
        }
    }
}

#[test]
fn a_context_placing_the_object_elsewhere_reads_as_its_offset_there() {
    // The text sits 5 further right at 1:10 than its 1:2 position would put it.
    let src = FIXTURE.replacen("10 -40\n20 0\n11 30", "10 -35\n20 0\n11 35", 1);
    assert_ne!(src, FIXTURE);
    let d = cadcraft_io::read_dxf(dxf(&src).as_bytes()).unwrap();
    let e = d.entity(Handle::parse_hex("30").unwrap()).unwrap();
    assert_eq!(e.common.anno_moves.len(), 1, "{:?}", e.common.anno_moves);
    assert_eq!(e.common.anno_moves[0].scale, "1:10");
    assert!(e.common.anno_moves[0].by.dist(cadcraft_geom::Vec2::new(5.0, 0.0)) < 1e-9);
    // An unmoved fixture has none.
    assert!(read().model.iter().all(|e| e.common.anno_moves.is_empty()));
    // Written back, the 1:10 context keeps its own position.
    let text = save(&d);
    let starts: Vec<f64> = contexts_of(&text, "30").iter().map(|c| num(&c.tags, 11)).collect();
    assert_eq!(starts, [30.0, 35.0]);
}

/// An object moved at one scale alone, the one the file is written at or another, or at each, is
/// there again after a save, and where it was at its other scale: a dimension's text places itself
/// there.
#[test]
fn offsets_made_in_cadcraft_survive_a_save() {
    // At survey coordinates, where 3,4 is small beside the object's own position.
    let far = cadcraft_geom::Mat3::translate(cadcraft_geom::Vec2::new(5_000_000.0, 4_000_000.0));
    for moved in [&["1:1"][..], &["1:50"], &["1:1", "1:50"]] {
        let mut d = made();
        // Text above its dimension line sits farther from it at the larger scale.
        d.dim_styles.iter_mut().for_each(|s| s.text_above = 1);
        let hs: Vec<Handle> = d.model.iter().map(|e| e.handle).collect();
        for h in &hs {
            d.modify_entity(*h, |e| {
                e.kind.transform(&far);
                moved.iter().for_each(|scale| e.common.move_at(scale, cadcraft_geom::Vec2::new(3.0, 4.0)));
            })
            .unwrap();
        }
        let dxf = save(&d);
        // Before, a dimension wasn't marked as holding a placed text (128) when only its contexts did.
        let older = dxf.replace(" 70\r\n161\r\n", " 70\r\n33\r\n");
        assert_eq!(older != dxf, moved.contains(&"1:50"));
        let dxf = [dxf, older].map(|text| cadcraft_io::read_dxf(text.as_bytes()).unwrap());
        #[cfg(target_arch = "wasm32")]
        let dwg: [Drawing; 0] = [];
        #[cfg(not(target_arch = "wasm32"))]
        let dwg = [cadcraft_io::read(&save_dwg(&d, cadcraft_io::Version::R2018), "x.dwg").unwrap()];
        for (back, h) in dxf.iter().chain(&dwg).flat_map(|back| hs.iter().map(move |h| (back, h))) {
            let (a, b) = (d.entity(*h).unwrap(), back.entity(*h).unwrap());
            for f in [1.0, 50.0] {
                let shown = |d: &Drawing, e: &cadcraft_doc::Entity| match cadcraft_doc::anno_draw(e, f, true) {
                    cadcraft_doc::AnnoDraw::Scaled { factor, by } => match cadcraft_doc::anno_placed(e, factor, by).kind {
                        EntityKind::Text(t) => (t.insert.xy(), false),
                        EntityKind::Dimension(dm) if dm.user_text_pos => (dm.text_mid.xy(), true),
                        EntityKind::Dimension(dm) => (cadcraft_render::dimension_in(d, &dm).text_pos, false),
                        k => panic!("{k:?}"),
                    },
                    m => panic!("{m:?}"),
                };
                let ((p, placed), (q, kept)) = (shown(&d, a), shown(back, b));
                assert!(p.dist(q) < 1e-6 && placed == kept, "{h:?} moved at {moved:?}, at {f}: {p:?} {placed} vs {q:?} {kept}");
            }
        }
    }
}

/// A move is not taken for rounding however far from the origin it is, and rounding there is no move.
#[test]
fn a_small_offset_far_from_the_origin_survives_a_save() {
    for (x, y, by) in [(5_000_000.0, 4_000_000.0, 0.005), (500_000_000.0, 5_000_000_000.0, 2.0)] {
        let mut d = made();
        let hs: Vec<Handle> = d.model.iter().filter(|e| matches!(e.kind, EntityKind::Text(_))).map(|e| e.handle).collect();
        assert!(!hs.is_empty());
        for h in &hs {
            d.modify_entity(*h, |e| {
                e.kind.transform(&cadcraft_geom::Mat3::translate(cadcraft_geom::Vec2::new(x, y)));
                e.common.move_at("1:1", cadcraft_geom::Vec2::new(by, 0.0));
            })
            .unwrap();
        }
        for back in saved_and_read(&d) {
            for h in &hs {
                let c = &back.entity(*h).unwrap().common;
                assert!((c.moved_at("1:1").x - by).abs() < 0.01 * by, "{h:?} at {x},{y}: {:?}", c.anno_moves);
                assert_eq!(c.anno_moves.len(), 1, "{h:?} at {x},{y}: {:?}", c.anno_moves);
            }
        }
    }
}

/// The landing and text of multileader `e` as it shows at annotation scale `f`.
fn mleader_shown(e: &cadcraft_doc::Entity, f: f64) -> (cadcraft_geom::Vec2, cadcraft_geom::Vec2) {
    let cadcraft_doc::AnnoDraw::Scaled { factor, by } = cadcraft_doc::anno_draw(e, f, true) else { panic!("hidden") };
    let EntityKind::MLeader(m) = cadcraft_doc::anno_placed(e, factor, by).kind else { panic!("multileader") };
    (m.landing.xy(), m.text.unwrap().insert.xy())
}

#[test]
fn a_multileader_moved_at_one_scale_keeps_it_through_dxf() {
    let (mut d, h) = with_mleader();
    d.modify_entity(h, |e| e.common.move_at("1:1", cadcraft_geom::Vec2::new(2.0, -1.0))).unwrap();
    let dxf_back = cadcraft_io::read_dxf(save(&d).as_bytes()).unwrap();
    let a = d.entity(h).unwrap();
    {
        let back = &dxf_back;
        let b = back.model.iter().find(|e| matches!(e.kind, EntityKind::MLeader(_))).unwrap();
        for f in [1.0, 10.0] {
            let ((la, ta), (lb, tb)) = (mleader_shown(a, f), mleader_shown(b, f));
            assert!(la.dist(lb) < 1e-6 && ta.dist(tb) < 1e-6, "at {f}: {la:?} {ta:?} vs {lb:?} {tb:?}");
        }
    }
}

/// A multileader moved at one scale alone is there again after a DWG round trip.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_multileader_moved_at_one_scale_keeps_it_through_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let (mut d, h) = with_mleader();
    d.modify_entity(h, |e| e.common.move_at("1:1", cadcraft_geom::Vec2::new(2.0, -1.0))).unwrap();
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let dwg_back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    let a = d.entity(h).unwrap();
    {
        let back = &dwg_back;
        let b = back.model.iter().find(|e| matches!(e.kind, EntityKind::MLeader(_))).unwrap();
        for f in [1.0, 10.0] {
            let ((la, ta), (lb, tb)) = (mleader_shown(a, f), mleader_shown(b, f));
            assert!(la.dist(lb) < 1e-6 && ta.dist(tb) < 1e-6, "at {f}: {la:?} {ta:?} vs {lb:?} {tb:?}");
        }
    }
}

/// The MULTILEADER entity's own 293 ("enable annotation scale", after its `CONTEXT_DATA{` block).
fn mleader_enable_annotation_scale(text: &str) -> Option<String> {
    let recs = records(text);
    let (_, t) = recs.iter().find(|(k, _)| k == "MULTILEADER")?;
    let close = t.iter().position(|(c, _)| *c == 301)?;
    t.iter().skip(close + 1).find(|(c, _)| *c == 293).map(|(_, v)| v.trim().to_string())
}

#[test]
fn an_annotative_multileader_has_annotation_scale_enabled() {
    // AutoCAD's ANNORESET passes over a multileader whose 293 is off, even with its contexts.
    let (d, h) = with_mleader();
    assert_eq!(mleader_enable_annotation_scale(&save(&d)).as_deref(), Some("1"));
    let mut plain = d.clone();
    plain.modify_entity(h, |e| e.common.anno_scales.clear()).unwrap();
    assert_eq!(mleader_enable_annotation_scale(&save(&plain)).as_deref(), Some("0"));
}

#[test]
fn hostile_context_positions_do_not_panic() {
    for bad in ["10 1e309\n20 nan\n11 inf", "10 x\n20 0\n11 -1e308", "10 -40\n20 0\n11 1e308"] {
        let src = FIXTURE.replacen("10 -40\n20 0\n11 30", bad, 1);
        let Ok(d) = cadcraft_io::read_dxf(dxf(&src).as_bytes()) else { continue };
        for e in d.model.iter() {
            assert!(e.common.anno_moves.iter().all(|m| m.by.is_finite()), "{:?}", e.common.anno_moves);
        }
        let _ = save(&d);
    }
}

/// Every kind of object with contexts, in the forms their groups differ in: justified and fitted
/// text, MText columns, each dimension with its text moved, multileaders with a block, several
/// leaders or no text; one on a layout, one at a single scale, one moved at one scale.
#[cfg(not(target_arch = "wasm32"))]
fn of_every_kind() -> Drawing {
    use cadcraft_doc::MTextColumnType::{Dynamic, Static};
    let mut d = Drawing::new_metric();
    d.header.set_str("CANNOSCALE", "1:50");
    let two = vec![AnnoScale::new("1:20", 1.0, 20.0), AnnoScale::new("1:50", 1.0, 50.0)];
    let common = Common { anno_scales: two, ..Common::default() };
    let text = |halign, valign, value: &str| {
        EntityKind::Text(Text {
            insert: Vec3::new(10.0, 20.0, 0.0),
            align_pt: Some(Vec3::new(40.0, 25.0, 0.0)),
            height: 2.5,
            value: value.into(),
            rotation: 0.3,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign,
            valign,
            backwards: false,
            upside_down: false,
        })
    };
    let mtext = |columns| cadcraft_doc::MText {
        insert: Vec3::new(5.0, 6.0, 0.0),
        height: 2.5,
        width: 30.0,
        attach: 5,
        rotation: 0.7,
        style: "Standard".into(),
        contents: "Camer\u{103} 5 m\u{b2}\\Pdou\u{103}".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns,
        background: None,
    };
    let columns = |kind, auto_height, heights: &[f64]| cadcraft_doc::MTextColumns {
        kind,
        count: 2,
        gutter: 4.0,
        height: 12.0,
        auto_height,
        heights: heights.to_vec(),
        flow_reversed: true,
    };
    let mut kinds = vec![
        text(HAlign::Right, VAlign::Top, "\u{218}antier"),
        text(HAlign::Fit, VAlign::Baseline, "fit"),
        text(HAlign::Middle, VAlign::Baseline, "middle"),
        EntityKind::MText(mtext(None)),
        EntityKind::MText(mtext(Some(columns(Static, false, &[])))),
        EntityKind::MText(mtext(Some(columns(Dynamic, true, &[])))),
        EntityKind::MText(mtext(Some(columns(Dynamic, false, &[12.0, 7.0])))),
    ];
    for kind in [
        DimKind::Linear { rotation: 0.4 },
        DimKind::Aligned,
        DimKind::Angular,
        DimKind::Angular3P,
        DimKind::Diameter,
        DimKind::Radius,
        DimKind::Ordinate { x_type: true, rotation: 0.0 },
        DimKind::Ordinate { x_type: false, rotation: 0.0 },
        DimKind::ArcLength,
    ] {
        for user_text_pos in [false, true] {
            kinds.push(EntityKind::Dimension(Dimension {
                kind,
                defpt: Vec3::new(100.0, 20.0, 0.0),
                text_mid: Vec3::new(55.0, 33.0, 0.0),
                p13: Vec3::new(1.0, 2.0, 0.0),
                p14: Vec3::new(100.0, 3.0, 0.0),
                p15: Vec3::new(50.0, -40.0, 0.0),
                p16: Vec3::new(60.0, 45.0, 0.0),
                text: String::new(),
                style: "Standard".into(),
                measurement: 100.0,
                text_rotation: 0.2,
                user_text_pos,
                block: None,
                insertion_point: Vec3::ZERO,
                overrides: Default::default(),
                assoc: Vec::new(),
                marks: Default::default(),
            }));
        }
    }
    let leader = |x: f64| vec![Vec3::new(x, 0.0, 0.0), Vec3::new(x, 3.0, 0.0)];
    let mleader = |leaders, text, block| {
        EntityKind::MLeader(cadcraft_doc::MLeader {
            leaders,
            landing: Vec3::new(10.0, 10.0, 0.0),
            dogleg: 0.36,
            text,
            style: "Standard".into(),
            arrow_size: 0.18,
            spline: false,
            block,
        })
    };
    let circle = EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::ZERO, radius: 1.0 });
    let mut block = cadcraft_doc::Block::new("TAG");
    block.entities.push(cadcraft_doc::Entity::new(d.new_handle(), circle));
    d.blocks.insert("TAG".into(), std::sync::Arc::new(block));
    let tag = cadcraft_doc::Insert { block: "TAG".into(), insert: Vec3::new(12.0, 11.0, 0.0), scale: Vec3::new(1.5, 1.5, 1.5), ..Default::default() };
    kinds.extend([
        mleader(vec![leader(0.0), leader(-4.0), leader(-9.0)], Some(mtext(None)), None),
        mleader(vec![leader(0.0)], None, Some(tag)),
        mleader(vec![leader(0.0)], None, None),
    ]);
    for k in kinds {
        d.add(&Space::Model, common.clone(), k).unwrap();
    }
    let one = Common { anno_scales: vec![AnnoScale::new("1:7", 1.0, 7.0)], ..Common::default() };
    d.add(&Space::Model, one, EntityKind::MText(mtext(None))).unwrap();
    let sheet = Space::Paper(d.layouts[0].name.clone());
    d.add(&sheet, common.clone(), text(HAlign::Center, VAlign::Middle, "sheet")).unwrap();
    let moved = d.add(&Space::Model, common, text(HAlign::Left, VAlign::Baseline, "moved")).unwrap();
    d.modify_entity(moved, |e| e.common.move_at("1:20", cadcraft_geom::Vec2::new(3.0, 4.0))).unwrap();
    d
}

/// An annotative object's sizes on paper, in millionths. Without an MText's columns, which a DWG
/// before 2018 doesn't keep yet, annotative or not (#2238, A10).
#[cfg(not(target_arch = "wasm32"))]
fn paper_size(e: &cadcraft_doc::Entity) -> Vec<f64> {
    let mtext = |t: &cadcraft_doc::MText| vec![t.height, t.width];
    let sizes = match &e.kind {
        EntityKind::Text(t) => vec![t.height],
        EntityKind::MText(t) => mtext(t),
        EntityKind::MLeader(m) => {
            let block = m.block.as_ref().map(|b| vec![b.scale.x, b.scale.y]).unwrap_or_default();
            [vec![m.arrow_size, m.dogleg], m.text.as_ref().map(mtext).unwrap_or_default(), block].concat()
        }
        _ => Vec::new(),
    };
    sizes.iter().map(|x| (x * 1e6).round()).collect()
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn every_kind_of_object_keeps_its_contexts_through_dwg() {
    let d = of_every_kind();
    let all: Vec<Handle> = d.model.iter().chain(d.layouts[0].entities.iter()).filter(|e| cadcraft_doc::is_annotative(e)).map(|e| e.handle).collect();
    assert_eq!(all.len(), 31);
    for version in DWG_WITH_CONTEXTS {
        let dwg = save_dwg(&d, version);
        let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
        // Saved once more from the DWG, the contexts are the same again.
        let again = save_dwg(&back, version);
        for h in &all {
            assert_dwg_contexts_as_in_dxf(&d, &dwg, &h.hex());
            assert_dwg_contexts_as_in_dxf(&back, &again, &h.hex());
            let (a, b) = (d.entity(*h).unwrap(), back.entity(*h).unwrap());
            assert_eq!(a.common.anno_scales, b.common.anno_scales, "{h:?}");
            let moves = |e: &cadcraft_doc::Entity| {
                e.common.anno_moves.iter().map(|m| (m.scale.clone(), (m.by.x * 1e6).round(), (m.by.y * 1e6).round())).collect::<Vec<_>>()
            };
            assert_eq!(moves(a), moves(b), "{h:?} {:?}", a.kind);
            assert_eq!(paper_size(a), paper_size(b), "{h:?} {:?}", a.kind);
        }
    }
}

/// The DWG writer can't write the contexts of a multileader without leaders: it keeps its scales
/// and its size on paper all the same.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn multileaders_without_leaders_keep_their_scales_through_dwg() {
    let mut d = of_every_kind();
    let all: Vec<Handle> = d.model.iter().filter(|e| matches!(e.kind, EntityKind::MLeader(_))).map(|e| e.handle).collect();
    for h in &all {
        d.modify_entity(*h, |e| {
            let EntityKind::MLeader(m) = &mut e.kind else { panic!("multileader") };
            m.leaders.clear();
            // No landing without a leader.
            m.dogleg = 0.0;
        })
        .unwrap();
    }
    for version in DWG_WITH_CONTEXTS {
        let back = cadcraft_io::read(&save_dwg(&d, version), "x.dwg").unwrap();
        for h in &all {
            let (a, b) = (d.entity(*h).unwrap(), back.entity(*h).unwrap());
            assert_eq!(a.common.anno_scales, b.common.anno_scales, "{version:?} {:?}", a.kind);
            assert_eq!(paper_size(a), paper_size(b), "{version:?} {:?}", a.kind);
        }
    }
}

/// A scale whose name has another ratio in the drawing's list (that list was reset, or the object
/// came from another drawing) or on another object, when the list lacks it, comes back with its
/// own ratio, and the object with its size.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn scales_that_differ_from_the_list_s_keep_their_ratio_through_dwg() {
    let mut listed = of_every_kind();
    for s in &mut listed.scales {
        s.drawing_units *= 5.0;
    }
    let mut unlisted = of_every_kind();
    unlisted.scales.retain(|s| s.name != "1:20");
    let all: Vec<Handle> = unlisted.model.iter().filter(|e| cadcraft_doc::is_annotative(e)).map(|e| e.handle).collect();
    for h in all.iter().skip(1).step_by(2) {
        unlisted.modify_entity(*h, |e| e.common.anno_scales[0].drawing_units = 25.0).unwrap();
    }
    // More than a SCALE holds of a name.
    let mut long = of_every_kind();
    let name = "é".repeat(128);
    long.scales.iter_mut().filter(|s| s.name == "1:20").for_each(|s| s.name.clone_from(&name));
    for h in &all {
        long.modify_entity(*h, |e| e.common.anno_scales.iter_mut().filter(|s| s.name == "1:20").for_each(|s| s.name.clone_from(&name))).unwrap();
    }
    assert!(long.model.iter().any(|e| e.common.anno_scales.iter().any(|s| s.name == name)));
    for (d, version) in [&listed, &unlisted, &long].into_iter().flat_map(|d| DWG_WITH_CONTEXTS.map(|v| (d, v))) {
        let back = cadcraft_io::read(&save_dwg(d, version), "x.dwg").unwrap();
        for a in d.model.iter().filter(|e| cadcraft_doc::is_annotative(e)) {
            let b = back.entity(a.handle).unwrap();
            assert_eq!(a.common.anno_scales, b.common.anno_scales, "{version:?} {:?}", a.kind);
            assert_eq!(paper_size(a), paper_size(b), "{version:?} {:?}", a.kind);
        }
    }
}

/// Another application's data in the extension dictionary of an annotative object stays there,
/// next to the contexts.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_annotative_object_keeps_the_data_of_other_applications() {
    use cadcraft_io::Version;
    let src = FIXTURE.replacen("360 32\n", "360 32\n3 MYAPP_DATA\n360 70\n", 1).replacen(
        "0 ENDSEC\n0 EOF",
        "0 XRECORD\n5 70\n330 31\n100 AcDbXrecord\n280 1\n1 wall 240\n0 ENDSEC\n0 EOF",
        1,
    );
    let d = cadcraft_io::read_dxf(dxf(&src).as_bytes()).unwrap();
    let dwg = |v| String::from_utf8_lossy(&craft_dwg::dwg_to_dxf(&save_dwg(&d, v)).unwrap()).into_owned();
    for (text, contexts) in [(save(&d), 2), (dwg(Version::R2004), 0), (dwg(Version::R2007), 2), (dwg(Version::R2018), 2)] {
        let recs = records(&text);
        let by_handle = |h: &str| recs.iter().find(|(_, t)| get(t, 5) == Some(h)).unwrap();
        let after = |t: &[(i32, String)], at: (i32, &str)| t.iter().skip_while(|(c, v)| (*c, v.as_str()) != at).nth(1).unwrap().1.clone();
        let dict = by_handle(&after(&by_handle("30").1, (102, "{ACAD_XDICTIONARY")));
        assert_eq!(get(&by_handle(&after(&dict.1, (3, "MYAPP_DATA"))).1, 1), Some("wall 240"));
        assert_eq!(dict.1.iter().filter(|(c, _)| *c == 3).count(), if contexts > 0 { 2 } else { 1 }, "{:?}", dict.1);
        assert_eq!(contexts_of(&text, "30").len(), contexts);
    }
}

/// `d` read back from a DXF and, where there is one, from a DWG.
fn saved_and_read(d: &Drawing) -> Vec<Drawing> {
    let mut out = vec![cadcraft_io::read_dxf(save(d).as_bytes()).unwrap()];
    #[cfg(not(target_arch = "wasm32"))]
    out.push(cadcraft_io::read(&save_dwg(d, cadcraft_io::Version::R2018), "x.dwg").unwrap());
    out
}

/// Aligned text has the height that fits it between its two points at every scale, so saving it
/// at one of them doesn't make it smaller, however often.
#[test]
fn annotative_aligned_text_keeps_its_height_through_saves() {
    let mut d = made();
    let h = d.model.iter().next().unwrap().handle;
    d.modify_entity(h, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            t.halign = HAlign::Aligned;
            t.align_pt = Some(Vec3::new(20.0, 0.0, 0.0));
        }
    })
    .unwrap();
    let height = |d: &Drawing| {
        let EntityKind::Text(t) = &d.entity(h).unwrap().kind else { panic!("text") };
        t.height
    };
    for first in saved_and_read(&d) {
        for again in saved_and_read(&first) {
            let (a, b) = (height(&first), height(&again));
            // Between points 20 apart its size is not 50 times the one on paper, nor a 50th.
            assert!((a - b).abs() < 1e-6 * a && a > 1.0, "{a} then {b}");
        }
    }
}

/// Two scales of one ratio are two places: text moved at the one is not moved at the other after
/// a save.
#[test]
fn an_offset_stays_with_its_scale_when_another_has_its_ratio() {
    let mut d = made();
    let alt = AnnoScale::new("Alt", 1.0, 1.0);
    d.scales.push(alt.clone());
    let hs: Vec<Handle> = d.model.iter().map(|e| e.handle).collect();
    for h in &hs {
        d.modify_entity(*h, |e| {
            e.common.anno_scales.push(alt.clone());
            e.common.move_at("1:1", cadcraft_geom::Vec2::new(3.0, 4.0));
        })
        .unwrap();
    }
    for back in saved_and_read(&d) {
        for h in &hs {
            let c = &back.entity(*h).unwrap().common;
            assert!(c.supports_scale("Alt") && c.moved_at("Alt").len() < 1e-6, "{h:?}: {:?}", c.anno_moves);
            assert!(c.moved_at("1:1").dist(cadcraft_geom::Vec2::new(3.0, 4.0)) < 1e-6, "{h:?}: {:?}", c.anno_moves);
        }
    }
}

#[test]
fn manual_dimension_context_at_the_automatic_anchor_stays_manual() {
    for default_manual in [false, true] {
        let mut d = made();
        d.dim_styles.iter_mut().for_each(|s| s.text_above = 1);
        let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
        let EntityKind::Dimension(dm) = cadcraft_doc::anno_scaled(d.entity(h).unwrap(), 50.0).kind else { unreachable!() };
        let at = cadcraft_render::dimension_in(&d, &dm).text_pos;
        let by = at - dm.text_mid.xy();
        d.modify_entity(h, |e| {
            e.common.anno_scales.push(AnnoScale::new("1:10", 1.0, 10.0));
            e.common.move_at("1:10", by);
            if default_manual {
                e.common.move_at("1:50", by);
            }
        })
        .unwrap();
        let mut back = cadcraft_io::read_dxf(save(&d).as_bytes()).unwrap();
        for _ in 0..2 {
            let e = back.entity(h).unwrap();
            for f in [10.0, 50.0] {
                let EntityKind::Dimension(shown) = back.anno_placed(e, f, e.common.moved_at_factor(f)).kind else { unreachable!() };
                assert_eq!(shown.user_text_pos, f == 10.0 || default_manual);
                if shown.user_text_pos {
                    assert!(shown.text_mid.xy().dist(at) < 1e-6);
                }
            }
            let EntityKind::Dimension(other) = back.anno_placed(e, 1.0, e.common.moved_at_factor(1.0)).kind else { unreachable!() };
            assert!(!other.user_text_pos);
            back = cadcraft_io::read_dxf(save(&back).as_bytes()).unwrap();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_contexts_keep_shared_placement_for_new_scales() {
    let mut d = made();
    for h in d.model.handles() {
        d.modify_entity(h, |e| {
            let by = cadcraft_geom::Vec2::new(3.0, 4.0);
            e.common.move_at("1:50", by);
            if matches!(e.kind, EntityKind::Dimension(_)) {
                e.common.move_at("1:1", by);
            }
        })
        .unwrap();
    }
    let back = cadcraft_io::read(&save_dwg(&d, cadcraft_io::Version::R2018), "x.dwg").unwrap();
    for h in d.model.handles() {
        let e = back.entity(h).unwrap();
        match &e.kind {
            EntityKind::Text(t) => assert!(t.insert.xy().len() < 1e-6),
            EntityKind::Dimension(dm) => assert!(!dm.user_text_pos),
            _ => unreachable!(),
        }
    }
}

#[test]
fn same_ratio_scales_keep_distinct_zero_offset_manual_placement() {
    let mut d = made();
    d.dim_styles.iter_mut().for_each(|s| s.text_above = 1);
    let s10 = AnnoScale::new("1:10", 1.0, 10.0);
    let alt = AnnoScale::new("Alt10", 1.0, 10.0);
    d.scales.push(s10.clone());
    d.scales.push(alt.clone());
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Dimension(_))).unwrap().handle;
    let EntityKind::Dimension(dm) = cadcraft_doc::anno_scaled(d.entity(h).unwrap(), 50.0).kind else { unreachable!() };
    let at = cadcraft_render::dimension_in(&d, &dm).text_pos;
    let by = at - dm.text_mid.xy();
    d.modify_entity(h, |e| {
        e.common.anno_scales.push(s10.clone());
        e.common.anno_scales.push(alt.clone());
        e.common.move_at("Alt10", by);
    })
    .unwrap();
    for mut back in saved_and_read(&d) {
        for (name, expect_manual) in [("1:10", false), ("Alt10", true)] {
            back.header.set_str("CANNOSCALE", name);
            let e = back.entity(h).unwrap();
            let cadcraft_doc::AnnoDraw::Scaled { factor, by } = back.anno_draw(e) else { unreachable!() };
            let EntityKind::Dimension(shown) = back.anno_placed(e, factor, by).kind else { unreachable!() };
            assert_eq!(shown.user_text_pos, expect_manual, "scale {name}: {:?}", e.common.anno_moves);
            if expect_manual {
                assert!(shown.text_mid.xy().dist(at) < 1e-6);
            }
        }
    }
}
