//! ATTOUT / ATTIN: attribute values exported to a tab-separated file, edited there, and read back
//! by handle in one undo step.

use cadcraft_doc::{EntityKind, Handle};
use cadcraft_engine::Session;
use serde_json::{Value, json};

fn block(s: &mut Session, name: &str, tags: &[&str]) {
    for (i, t) in tags.iter().enumerate() {
        s.execute("attdef", &json!({"tag": t, "default": "", "at": [0, i as f64], "height": 0.5})).unwrap();
    }
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": name, "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
}

fn insert(s: &mut Session, name: &str, x: f64, attribs: Value) -> Handle {
    let r = s.execute("insert", &json!({"name": name, "at": [x, 5], "attribs": attribs})).unwrap();
    Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap()
}

/// The value of attribute `tag` of reference `h`.
fn value(s: &Session, h: Handle, tag: &str) -> String {
    let Some(EntityKind::Insert(i)) = s.doc().unwrap().entity(h).map(|e| &e.kind) else { panic!("not a reference") };
    i.attribs.iter().find(|a| a.tag == tag).unwrap().text.value.clone()
}

/// Every attribute value of every reference, for "nothing changed" checks.
fn all_values(s: &Session) -> Vec<(Handle, String, String)> {
    let d = s.doc().unwrap();
    d.model
        .iter()
        .filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some((e.handle, i)) } else { None })
        .flat_map(|(h, i)| i.attribs.iter().map(move |a| (h, a.tag.clone(), a.text.value.clone())))
        .collect()
}

struct Drawing {
    s: Session,
    valves: [Handle; 2],
    pump: Handle,
}

/// VALVE (PART, QTY) twice and PUMP (PART), one value holding a tab, a quote and a line break.
fn drawing() -> Drawing {
    let mut s = Session::new();
    block(&mut s, "VALVE", &["PART", "QTY"]);
    block(&mut s, "PUMP", &["PART"]);
    let valves = [
        insert(&mut s, "VALVE", 0.0, json!({"PART": "V-1", "QTY": "2"})),
        insert(&mut s, "VALVE", 10.0, json!({"PART": "V-2\tlarge \"6\"\nnote", "QTY": "1"})),
    ];
    let pump = insert(&mut s, "PUMP", 30.0, json!({"PART": "P-9"}));
    Drawing { s, valves, pump }
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("cadcraft-attin-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn attout_then_edited_attin_changes_the_named_values_in_one_undo_step() {
    let Drawing { mut s, valves, pump } = drawing();
    let dir = temp_dir("roundtrip");
    // ATTOUT writes tab-separated text whatever the extension.
    let file = dir.join("attributes.csv");
    let path = file.to_str().unwrap();
    s.execute("attout", &json!({ "file": path })).unwrap();
    let exported = std::fs::read_to_string(&file).unwrap();

    // Read back unchanged, nothing changes: the tab, quote and line break survive the trip.
    let before = all_values(&s);
    let undo = s.state().unwrap().undo.len();
    let r = s.execute("attin", &json!({ "file": path })).unwrap();
    assert_eq!(r["changed"], 0, "{r}");
    assert_eq!(all_values(&s), before);
    assert_eq!(s.state().unwrap().undo.len(), undo, "an unchanged file adds no undo step");

    // Edited values come back; the rest stay.
    let edited = exported.replace("P-9", "P-10").replace("V-2\tlarge \"\"6\"\"\nnote", "V-2\tsmall\nnote");
    assert_ne!(edited, exported);
    std::fs::write(&file, &edited).unwrap();
    s.cmdline("attin").unwrap();
    s.cmdline(path).unwrap();
    assert!(s.running.is_none());
    assert!(s.log.iter().any(|l| l.contains("changed")), "{:?}", s.log);
    assert_eq!(value(&s, pump, "PART"), "P-10");
    assert_eq!(value(&s, valves[1], "PART"), "V-2\tsmall\nnote");
    assert_eq!(value(&s, valves[1], "QTY"), "1");
    assert_eq!(value(&s, valves[0], "PART"), "V-1");

    // One undo restores every value.
    s.undo().unwrap();
    assert_eq!(all_values(&s), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `text` as a spreadsheet saves "Unicode text": the byte order mark, then two bytes per unit.
fn utf16(text: &str, bytes: fn(u16) -> [u8; 2]) -> Vec<u8> {
    std::iter::once(0xFEFF).chain(text.encode_utf16()).flat_map(bytes).collect()
}

#[test]
fn attin_reads_a_file_a_spreadsheet_saved_as_utf_16() {
    let dir = temp_dir("utf16");
    let file = dir.join("attributes.txt");
    let path = file.to_str().unwrap();
    for (order, bytes) in [("little-endian", u16::to_le_bytes as fn(u16) -> [u8; 2]), ("big-endian", u16::to_be_bytes)] {
        let Drawing { mut s, valves, pump } = drawing();
        s.execute("attout", &json!({ "file": path })).unwrap();
        // One value outside ASCII and one outside the basic plane (a surrogate pair in UTF-16).
        let edited = std::fs::read_to_string(&file).unwrap().replace("P-9", "Ø 40 \u{1F527}");
        std::fs::write(&file, utf16(&edited, bytes)).unwrap();
        let r = s.execute("attin", &json!({ "file": path })).unwrap();
        assert_eq!(r["changed"], 1, "{order}: {r}");
        assert_eq!(value(&s, pump, "PART"), "Ø 40 \u{1F527}", "{order}");
        // The quoted value with a tab, a quote and a line break came through as it was.
        assert_eq!(value(&s, valves[1], "PART"), "V-2\tlarge \"6\"\nnote", "{order}");

        // Not valid UTF-16 after the mark: half a unit at the end, and a surrogate with no partner.
        // Nothing is read from either, so no value is replaced by a stand-in character.
        let before = all_values(&s);
        let good = utf16(&edited.replace("V-1", "V-7"), bytes);
        let mut odd = good.clone();
        odd.push(0x41);
        let mut lone = good.clone();
        lone.extend(bytes(0xD800));
        for (what, bad) in [("an odd byte count", odd), ("a lone surrogate", lone)] {
            std::fs::write(&file, bad).unwrap();
            let e = s.execute("attin", &json!({ "file": path })).unwrap_err().to_string();
            assert!(e.contains("UTF-16"), "{order}, {what}: {e}");
            assert_eq!(all_values(&s), before, "{order}, {what}");
        }
        // The same bytes without the damage at the end are read.
        std::fs::write(&file, good).unwrap();
        assert_eq!(s.execute("attin", &json!({ "file": path })).unwrap()["changed"], 1, "{order}");
        assert_eq!(value(&s, valves[0], "PART"), "V-7", "{order}");
    }

    // UTF-16 without its mark is not guessed at. The value outside ASCII makes the bytes no UTF-8
    // either, so it is the decoder that refuses them, and it names the mark that is missing.
    let Drawing { mut s, .. } = drawing();
    s.execute("attout", &json!({ "file": path })).unwrap();
    let before = all_values(&s);
    let unmarked = utf16(&std::fs::read_to_string(&file).unwrap().replace("P-9", "Ø 40"), u16::to_le_bytes);
    std::fs::write(&file, &unmarked[2..]).unwrap();
    let e = s.execute("attin", &json!({ "file": path })).unwrap_err().to_string();
    assert!(e.contains("byte order mark"), "{e}");
    assert_eq!(all_values(&s), before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn attin_reports_rows_it_leaves_alone() {
    let Drawing { mut s, valves, pump } = drawing();
    // PUMP's PART becomes a constant of the definition; the reference keeps no attribute for it.
    let d = s.doc_mut().unwrap();
    let b = std::sync::Arc::make_mut(d.blocks.get_mut("PUMP").unwrap());
    let def = b.entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().handle;
    b.entities.modify(def, |e| {
        if let EntityKind::AttDef(a) = &mut e.kind {
            a.constant = true;
            a.text.value = "FIXED".into();
        }
    });
    s.doc_mut()
        .unwrap()
        .modify_entity(pump, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs.clear();
            }
        })
        .unwrap();
    // The second valve goes on a locked layer.
    s.execute("layer.new", &json!({"name": "L"})).unwrap();
    s.execute("layer.current", &json!({"name": "L"})).unwrap();
    let locked = insert(&mut s, "VALVE", 50.0, json!({"PART": "V-3", "QTY": "4"}));
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    let circle = s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap()["handle"].as_str().unwrap().to_string();

    let rows = [
        format!("VALVE\t{}\tV-1b\t2", valves[0].hex()),
        format!("VALVE\t{}\tV-3b\t4", locked.hex()),
        format!("PUMP\t{}\tP-0\t7", pump.hex()),
        "VALVE\tFFFFFF\tX\t1".to_string(),
        format!("CIRCLE\t{circle}\tX\t1"),
    ];
    let text = format!("Name\tHandle\tPART\tQTY\r\n{}\r\n", rows.join("\r\n"));
    let r = s.execute("attin", &json!({ "text": text })).unwrap();

    assert_eq!(value(&s, valves[0], "PART"), "V-1b", "a good row still applies");
    assert_eq!(r["references"], 1, "{r}");
    assert_eq!(r["notFound"], json!(["FFFFFF"]), "{r}");
    assert_eq!(r["notBlockReferences"], json!([circle]), "{r}");
    assert_eq!(r["locked"], json!([locked.hex()]), "{r}");
    assert_eq!(value(&s, locked, "PART"), "V-3", "a reference on a locked layer is left alone");
    assert_eq!(r["unknownTags"], json!([{"reference": pump.hex(), "tags": ["QTY"]}]), "{r}");
    assert_eq!(r["constantTags"], json!([{"reference": pump.hex(), "tags": ["PART"]}]), "{r}");

    // At the command line the report names the tags too, not only the references.
    let dir = temp_dir("report");
    let file = dir.join("attributes.txt");
    std::fs::write(&file, &text).unwrap();
    let mark = s.log_mark();
    s.cmdline("attin").unwrap();
    s.cmdline(file.to_str().unwrap()).unwrap();
    let said = s.log_since(mark).join("\n");
    for tag in ["QTY", "PART"] {
        assert!(said.lines().any(|l| l.contains(&pump.hex()) && l.contains(tag)), "{tag} of {} is not named in:\n{said}", pump.hex());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A drawing file has no line break in a single-line attribute, so a value with one would be
/// another after saving. A multiline attribute takes it.
#[test]
fn attin_leaves_a_single_line_attribute_that_would_get_a_line_break() {
    let Drawing { mut s, valves, .. } = drawing();
    s.doc_mut()
        .unwrap()
        .modify_entity(valves[1], |e| {
            let EntityKind::Insert(i) = &mut e.kind else { panic!("not a reference") };
            let text = json!({"insert": [10, 5, 0], "height": 0.5, "contents": "V-2"});
            i.attribs[0].text.value = "V-2".into();
            i.attribs[0].multiline = Some(serde_json::from_value(json!({"mtext": text, "readAs": "V-2"})).unwrap());
        })
        .unwrap();
    for line_break in ["\n", "\r\n", "\r"] {
        let (h, multi) = (valves[0].hex(), valves[1].hex());
        let text = format!("Handle\tPART\tQTY\r\n{h}\t\"Steel{line_break}T=8\"\t5\r\n{multi}\t\"Steel{line_break}T=8\"\t1\r\n");
        let r = s.execute("attin", &json!({ "text": text })).unwrap();
        assert_eq!(value(&s, valves[0], "PART"), "V-1", "{line_break:?}: {r}");
        assert_eq!(value(&s, valves[0], "QTY"), "5", "the rest of the row applies");
        assert_eq!(value(&s, valves[1], "PART"), format!("Steel{line_break}T=8"), "a multiline attribute");
        assert_eq!(r["lineBreakTags"], json!([{"reference": h, "tags": ["PART"]}]), "{r}");
    }
}

#[test]
fn malformed_or_oversized_files_change_nothing() {
    let Drawing { mut s, valves, .. } = drawing();
    let before = all_values(&s);
    let undo = s.state().unwrap().undo.len();
    let h = valves[0].hex();
    let good = format!("VALVE\t{h}\tCHANGED\t9");
    let bad = [
        // A good row first: a later bad one must still stop it.
        format!("Name\tHandle\tPART\tQTY\r\n{good}\r\nVALVE\t\"open\t1\t2\r\n"),
        format!("Name\tHandle\tPART\tQTY\r\n{good}\r\nVALVE\t{}\tshort\r\n", valves[1].hex()),
        format!("Name\tHandle\tPART\tQTY\r\n{good}\r\n{good}\r\n"),
        "Name\tPART\tQTY\r\nVALVE\tCHANGED\t9\r\n".to_string(),
        format!("Name\tHandle\tPART\tpart\r\n{good}\r\n"),
        format!("Name\tHandle\tPART\tQTY\r\n{good}\r\nVALVE\t{}\t6\" pipe\t1\r\n", valves[1].hex()),
        // Two quotes, neither as ATTOUT writes them: a bare one, and a field left open at the end.
        format!("Name\tHandle\tPART\tQTY\r\nVALVE\t{h}\t6\" pipe\t9\r\nVALVE\t{}\tX\t\"open", valves[1].hex()),
        format!("Name\tHandle\tPART\tQTY\r\nVALVE\t{h}\t{}\t9\r\n", "x".repeat(70_000)),
        format!("Name\tHandle\tPART\tQTY\r\n{good}\r\n{}", "\t".repeat(9 << 20)),
        String::new(),
    ];
    for text in bad {
        assert!(s.execute("attin", &json!({ "text": text })).is_err(), "{:.80}", text);
        assert_eq!(all_values(&s), before);
        assert_eq!(s.state().unwrap().undo.len(), undo);
    }
    assert!(s.execute("attin", &json!({})).is_err());
}

#[test]
fn a_bad_row_is_named_where_the_file_shows_it() {
    let Drawing { mut s, valves, .. } = drawing();
    let (a, b) = (valves[0].hex(), valves[1].hex());
    let header = "Name\tHandle\tPART\tQTY";
    let short = format!("VALVE\t{b}\tshort");
    // The bad row is the fourth a spreadsheet shows: a blank row and a row stand above it, and the
    // value with a line break in it puts the bad row on the file's fifth line.
    let plain = format!("{header}\r\n\r\nVALVE\t{a}\tone line\t2\r\n{short}\r\n");
    let broken = format!("{header}\r\n\r\nVALVE\t{a}\t\"two\r\nlines\"\t2\r\n{short}\r\n");
    let twice = format!("{header}\r\n\r\nVALVE\t{a}\t\"two\r\nlines\"\t2\r\nVALVE\t{a}\tX\t1\r\n");
    let long = format!("{header}\r\n\r\nVALVE\t{a}\t\"two\r\nlines\"\t2\r\nVALVE\t{b}\t{}\t1\r\n", "x".repeat(70_000));
    let said = |s: &mut Session, text: &str| s.execute("attin", &json!({ "text": text })).unwrap_err().to_string();

    let e = said(&mut s, &plain);
    assert!(e.contains("row 4") && !e.contains("line"), "rows and lines agree here, so the row alone is named: {e}");
    for (what, text) in [("too few fields", &broken), ("a handle twice", &twice), ("a value too long", &long)] {
        let e = said(&mut s, text);
        assert!(e.contains("row 4") && e.contains("line 5"), "{what}: {e}");
    }
}

#[test]
fn attout_says_when_attin_will_not_read_its_file_back() {
    let Drawing { mut s, pump, .. } = drawing();
    let dir = temp_dir("limits");
    let file = dir.join("attributes.txt");
    let path = file.to_str().unwrap();

    let r = s.execute("attout", &json!({ "file": path })).unwrap();
    assert!(r.get("attinRefuses").is_none(), "{r}");
    assert!(s.execute("attin", &json!({ "file": path })).is_ok());

    // A value grows until ATTIN refuses the exported file; that is the export ATTOUT must flag.
    // Whatever the limit is, the two commands agree about it.
    let mut flagged = false;
    for len in [1_000usize, 50_000, 100_000, 1_000_000] {
        s.doc_mut()
            .unwrap()
            .modify_entity(pump, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    i.attribs[0].text.value = "x".repeat(len);
                }
            })
            .unwrap();
        let r = s.execute("attout", &json!({ "file": path })).unwrap();
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains(&"x".repeat(len)), "the file is written in full either way ({len} bytes)");
        let read_back = s.execute("attin", &json!({ "file": path }));
        let refused = r.get("attinRefuses").is_some();
        assert_eq!(refused, read_back.is_err(), "{len} bytes: {:?} / {read_back:?}", r.get("attinRefuses"));
        flagged |= refused;

        // The command line says the same after "Written to".
        let mark = s.log_mark();
        for line in ["attout", "*", path] {
            s.cmdline(line).unwrap();
        }
        assert!(s.running.is_none());
        let said = s.log_since(mark).join("\n");
        assert_eq!(said.contains("ATTIN will not read"), refused, "{len} bytes:\n{:.300}", said);
    }
    assert!(flagged, "no export here passed ATTIN's limits, so the test showed nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn attout_says_so_when_attin_will_refuse_the_header() {
    let Drawing { mut s, pump, .. } = drawing();
    let dir = temp_dir("header");
    let file = dir.join("attributes.txt");
    let path = file.to_str().unwrap();
    // An attribute read from a file with no tag keeps an empty one; ATTOUT gives it a column whose
    // header cell is empty, and ATTIN takes no column without a tag.
    s.doc_mut()
        .unwrap()
        .modify_entity(pump, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs[0].tag.clear();
            }
        })
        .unwrap();
    let r = s.execute("attout", &json!({ "file": path })).unwrap();
    let read_back = s.execute("attin", &json!({ "file": path }));
    assert!(read_back.is_err(), "the export has a column without a tag: {}", std::fs::read_to_string(&file).unwrap());
    assert!(r.get("attinRefuses").is_some(), "ATTIN refuses the file ({read_back:?}) and ATTOUT did not say so: {r}");
    let _ = std::fs::remove_dir_all(&dir);
}
