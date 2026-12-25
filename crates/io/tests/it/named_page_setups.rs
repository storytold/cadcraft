//! Named page setups: the PLOTSETTINGS objects of the `ACAD_PLOTSETTINGS` dictionary (Autodesk
//! DXF Reference, PLOTSETTINGS: group 1 is the page setup name, group 70 bit 1024 "ModelType")
//! are read into the drawing and written from it, through DXF and DWG, and keep what other
//! programs hang on them (xdata, extension dictionaries, reactors). Synthetic input only.

use cadcraft_doc::{Drawing, NamedPageSetup, PageSetup};
use cadcraft_io::{read, write, write_dxf};

/// One PLOTSETTINGS record owned by `owner`, with groups for every field the Reference lists and
/// `extra` (an extension dictionary group) after its reactors and `xdata` at its end.
fn plot_settings(handle: &str, owner: &str, name: &str, device: &str, paper: &str, flags: i64, [extra, xdata]: [&str; 2]) -> String {
    format!(
        "0\nPLOTSETTINGS\n5\n{handle}\n102\n{{ACAD_REACTORS\n330\n{owner}\n102\n}}\n{extra}330\n{owner}\n100\nAcDbPlotSettings\n\
         1\n{name}\n2\n{device}\n4\n{paper}\n6\nNamed view\n40\n5.0\n41\n6.0\n42\n7.0\n43\n8.0\n44\n297.0\n45\n420.0\n\
         46\n1.5\n47\n2.5\n48\n0.0\n49\n0.0\n140\n0.0\n141\n0.0\n142\n1.0\n143\n100.0\n70\n{flags}\n72\n1\n73\n1\n74\n5\n\
         7\nmonochrome.ctb\n75\n0\n147\n0.01\n148\n0.0\n149\n0.0\n{xdata}"
    )
}

/// A new drawing's DXF text with its code lines trimmed.
fn new_drawing_text() -> String {
    let text = write_dxf(&Drawing::new_metric());
    text.lines().enumerate().map(|(i, l)| if i % 2 == 0 { format!("{}\n", l.trim()) } else { format!("{l}\n") }).collect()
}

/// `text` with a root dictionary entry `ACAD_PLOTSETTINGS` → FFF00 and `objects` before the end
/// of the OBJECTS section; `{root}` in `objects` is the root dictionary's handle.
fn with_objects(text: &str, objects: &str) -> String {
    let start = text.find("2\nOBJECTS\n0\nDICTIONARY\n5\n").unwrap() + "2\nOBJECTS\n0\nDICTIONARY\n5\n".len();
    let root = text[start..].lines().next().unwrap().to_string();
    let at = text[start..].find("3\nACAD_GROUP\n").unwrap() + start;
    let mut out = format!("{}3\nACAD_PLOTSETTINGS\n350\nFFF00\n{}", &text[..at], &text[at..]);
    let end = out.rfind("0\nENDSEC\n0\nEOF\n").unwrap();
    out.insert_str(end, &objects.replace("{root}", &root));
    out
}

const XDICT: &str = "102\n{ACAD_XDICTIONARY\n360\nFFF10\n102\n}\n";
const XDATA: &str = "1001\nTESTAPP\n1000\nkept text\n1070\n7\n";

/// A DXF with an `ACAD_PLOTSETTINGS` dictionary (with its own xdata) holding two named page
/// setups: a layout one ("A3 for checking", a PDF device, ISO A3, 1:100) with an extension
/// dictionary (holding an XRECORD) and xdata, and a Model one ("Model draft").
fn source() -> String {
    let objects = format!(
        "0\nDICTIONARY\n5\nFFF00\n102\n{{ACAD_REACTORS\n330\n{{root}}\n102\n}}\n330\n{{root}}\n100\nAcDbDictionary\n281\n1\n\
         3\nA3 for checking\n350\nFFF01\n3\nModel draft\n350\nFFF02\n1001\nTESTAPP\n1000\ndict note\n{}{}\
         0\nDICTIONARY\n5\nFFF10\n330\nFFF01\n100\nAcDbDictionary\n281\n1\n3\nTESTDATA\n360\nFFF11\n\
         0\nXRECORD\n5\nFFF11\n330\nFFF10\n100\nAcDbXrecord\n280\n1\n1\nhello\n",
        plot_settings("FFF01", "FFF00", "A3 for checking", "DWG To PDF.pc3", "ISO_full_bleed_A3_(297.00_x_420.00_MM)", 688, [XDICT, XDATA]),
        plot_settings("FFF02", "FFF00", "Model draft", "none_device", "ISO_A4_(210.00_x_297.00_MM)", 1024 | 16 | 128, ["", ""]),
    );
    with_objects(&new_drawing_text(), &objects)
}

/// The records of a DXF text: (type, groups as (code, value)).
fn all_records(text: &str) -> Vec<(String, Vec<(i32, String)>)> {
    let lines: Vec<&str> = text.lines().collect();
    let pairs: Vec<(i32, String)> =
        lines.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0].trim().parse().unwrap(), c[1].trim().to_string())).collect();
    let mut out: Vec<(String, Vec<(i32, String)>)> = Vec::new();
    for (code, value) in pairs {
        if code == 0 {
            out.push((value, Vec::new()));
        } else if let Some(last) = out.last_mut() {
            last.1.push((code, value));
        }
    }
    out
}

/// The record with handle `h`.
fn by_handle<'a>(recs: &'a [(String, Vec<(i32, String)>)], h: &str) -> &'a [(i32, String)] {
    &recs.iter().find(|(_, g)| g.iter().any(|(c, v)| *c == 5 && v.eq_ignore_ascii_case(h))).unwrap().1
}

/// The PLOTSETTINGS records of a DXF text: (page setup name, its groups).
fn records(text: &str) -> Vec<(String, Vec<(i32, String)>)> {
    all_records(text).into_iter().filter(|(k, _)| k == "PLOTSETTINGS").map(|(_, g)| (group(&g, 1).unwrap_or_default().to_string(), g)).collect()
}

/// How many dictionary entries of a DXF text are keyed `ACAD_PLOTSETTINGS`.
fn key_count(text: &str) -> usize {
    all_records(text).iter().flat_map(|(_, g)| g).filter(|g| g.0 == 3 && g.1 == "ACAD_PLOTSETTINGS").count()
}

/// The owner: the first group 330 outside the `102` groups.
fn owner(groups: &[(i32, String)]) -> Option<&str> {
    let mut inside = false;
    for (code, value) in groups {
        match code {
            102 => inside = value.starts_with('{'),
            330 if !inside => return Some(value),
            _ => {}
        }
    }
    None
}

fn group(groups: &[(i32, String)], code: i32) -> Option<&str> {
    groups.iter().find(|g| g.0 == code).map(|g| g.1.as_str())
}

/// The groups from the first `code` on.
fn from(groups: &[(i32, String)], code: i32) -> Vec<(i32, String)> {
    groups.iter().skip_while(|g| g.0 != code).cloned().collect()
}

/// The setups of `d` by name, model flag, device, paper, landscape and scale.
fn summary(d: &Drawing) -> Vec<(String, bool, String, String, bool, f64)> {
    d.page_setups.iter().map(|s| (s.name.clone(), s.model, s.page.device.clone(), s.page.paper.clone(), s.page.landscape, s.page.scale)).collect()
}

/// What other programs hang on the named page setups in a saved DXF `text`: the dictionary's
/// xdata and reactor, and "A3 for checking"'s xdata and extension dictionary (with its XRECORD).
fn assert_foreign_data_kept(text: &str, context: &str) {
    let recs = all_records(text);
    let root = &recs.iter().find(|(k, _)| k == "DICTIONARY").unwrap().1;
    let entry = root.windows(2).find(|w| w[0] == (3, "ACAD_PLOTSETTINGS".to_string())).map(|w| w[1].1.clone()).unwrap();
    let dict = by_handle(&recs, &entry);
    let root_handle = group(root, 5).unwrap();
    assert_eq!(from(dict, 1001), [(1001, "TESTAPP".to_string()), (1000, "dict note".to_string())], "{context}: the dictionary's xdata");
    assert_eq!(&dict[1..4], [(102, "{ACAD_REACTORS".to_string()), (330, root_handle.to_string()), (102, "}".to_string())], "{context}: its reactor");
    assert_eq!(owner(dict), Some(root_handle), "{context}: its owner");
    let (_, a3) = records(text).into_iter().find(|(n, _)| n == "A3 for checking").unwrap();
    // The file's xdata, as it was (CADCraft may add its own after it: a paper-unit marker).
    let xdata = from(&a3, 1001);
    assert_eq!(
        xdata[..3.min(xdata.len())],
        [(1001, "TESTAPP".to_string()), (1000, "kept text".to_string()), (1070, "7".to_string())],
        "{context}: xdata"
    );
    assert!(xdata[3.min(xdata.len())..].first().is_none_or(|g| *g == (1001, "CADCRAFT".to_string())), "{context}: {xdata:?}");
    let xdict = a3.windows(2).find(|w| w[0] == (102, "{ACAD_XDICTIONARY".to_string())).map(|w| w[1].1.clone()).expect("extension dictionary");
    let xd = by_handle(&recs, &xdict);
    assert_eq!(group(xd, 330), group(&a3, 5), "{context}: the extension dictionary is the setup's");
    let record = xd.windows(2).find(|w| w[0] == (3, "TESTDATA".to_string())).map(|w| w[1].1.clone()).unwrap();
    assert_eq!(group(by_handle(&recs, &record), 1), Some("hello"), "{context}: the XRECORD in it");
}

#[test]
fn named_page_setups_are_read_into_the_drawing() {
    let d = read(source().as_bytes(), "source.dxf").unwrap();
    assert_eq!(
        summary(&d),
        vec![
            ("A3 for checking".to_string(), false, "DWG To PDF.pc3".to_string(), "ISO full bleed A3 (297.00 x 420.00 MM)".to_string(), true, 0.01),
            ("Model draft".to_string(), true, "None".to_string(), "ISO A4 (210.00 x 297.00 MM)".to_string(), true, 0.01),
        ]
    );
    // A named setup is not a layout: the layouts keep their own pages.
    assert!(d.layouts.iter().all(|l| l.page.device != "DWG To PDF.pc3"));
}

#[test]
fn unchanged_named_page_setups_are_saved_as_read_with_their_foreign_data() {
    let d = read(source().as_bytes(), "source.dxf").unwrap();
    let text = String::from_utf8(write(&d, "saved.dxf").unwrap()).unwrap();
    assert_eq!(key_count(&text), 1, "the key is written once");
    let (want, got) = (records(&source()), records(&text));
    assert_eq!(got.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["A3 for checking", "Model draft"]);
    for ((name, w), (_, g)) in want.iter().zip(&got) {
        assert_eq!(from(w, 100), from(g, 100), "{name}: its groups from AcDbPlotSettings on, as read");
    }
    assert_foreign_data_kept(&text, "unchanged");
    let back = read(text.as_bytes(), "saved.dxf").unwrap();
    assert_eq!(summary(&back), summary(&d));
}

#[test]
fn an_edited_named_page_setup_keeps_its_foreign_data() {
    let mut d = read(source().as_bytes(), "source.dxf").unwrap();
    d.page_setups[0].page.scale = 0.02;
    d.page_setups[0].page.device = "CADCraft PDF".into();
    let text = String::from_utf8(write(&d, "edited.dxf").unwrap()).unwrap();
    let saved = records(&text);
    assert_eq!(group(&saved[0].1, 2), Some("CADCraft PDF"));
    // Fields CADCraft does not model (6) stay as the file had them, and so does a plot offset
    // (46) the edit did not change.
    assert_eq!(group(&saved[0].1, 6), Some("Named view"));
    assert_eq!(group(&saved[0].1, 46), Some("1.5"));
    // The other setup is untouched.
    assert_eq!(from(&saved[1].1, 100), from(&records(&source())[1].1, 100));
    assert_foreign_data_kept(&text, "edited");
    let back = read(text.as_bytes(), "edited.dxf").unwrap();
    assert_eq!(back.page_setups[0].page.scale, 0.02);
    assert_eq!(back.page_setups[0].page.device, "CADCraft PDF");
    // Its paper units (millimetres, group 72 = 1) too.
    assert_eq!(back.page_setups[0].page.paper_mm, Some(true));
}

#[test]
fn a_renamed_named_page_setup_changes_its_key_and_name() {
    let mut d = read(source().as_bytes(), "source.dxf").unwrap();
    d.page_setups[0].name = "A3 check v2".into();
    let text = String::from_utf8(write(&d, "renamed.dxf").unwrap()).unwrap();
    let saved = records(&text);
    assert_eq!(group(&saved[0].1, 1), Some("A3 check v2"));
    let keys: Vec<String> = all_records(&text).into_iter().flat_map(|(_, g)| g).filter(|g| g.0 == 3).map(|g| g.1).collect();
    assert!(keys.iter().any(|k| k == "A3 check v2"), "the dictionary key: {keys:?}");
    assert!(!text.contains("A3 for checking"));
    let back = read(text.as_bytes(), "renamed.dxf").unwrap();
    assert_eq!(back.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["A3 check v2", "Model draft"]);
}

#[test]
fn a_removed_named_page_setup_is_not_written_back() {
    let mut d = read(source().as_bytes(), "source.dxf").unwrap();
    d.page_setups.remove(0);
    let text = String::from_utf8(write(&d, "removed.dxf").unwrap()).unwrap();
    assert_eq!(records(&text).iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["Model draft"]);
    // What it owned goes with it; the dictionary keeps its own xdata.
    assert!(!text.contains("TESTDATA") && !text.contains("kept text"));
    assert!(!text.contains("A3 for checking"), "nor its dictionary entry");
    assert!(text.contains("dict note"));
    let back = read(text.as_bytes(), "removed.dxf").unwrap();
    assert_eq!(back.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Model draft"]);
}

#[test]
fn a_page_setup_made_in_cadcraft_joins_the_dictionary_the_file_had() {
    let mut d = read(source().as_bytes(), "source.dxf").unwrap();
    d.page_setups.push(NamedPageSetup {
        name: "Made here".into(),
        model: false,
        page: PageSetup { device: "CADCraft PDF".into(), scale: 0.005, ..PageSetup::default() },
        file: None,
    });
    let text = String::from_utf8(write(&d, "added.dxf").unwrap()).unwrap();
    assert_eq!(key_count(&text), 1);
    assert_eq!(records(&text).iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["A3 for checking", "Model draft", "Made here"]);
    assert_foreign_data_kept(&text, "added");
    let back = read(text.as_bytes(), "added.dxf").unwrap();
    assert_eq!(summary(&back), summary(&d));
}

#[test]
fn a_page_setup_made_in_cadcraft_is_written_with_its_own_paper_and_device() {
    let mut d = Drawing::new_metric();
    let page = PageSetup {
        device: "CADCraft PDF".into(),
        paper: "ISO A1 (594.00 x 841.00 MM)".into(),
        width_mm: 594.0,
        height_mm: 841.0,
        landscape: true,
        scale: 0.01,
        ..PageSetup::default()
    };
    d.page_setups.push(NamedPageSetup { name: "A1 1-100".into(), model: false, page, file: None });
    d.page_setups.push(NamedPageSetup {
        name: "Model fit".into(),
        model: true,
        page: PageSetup { scale_to_fit: true, ..PageSetup::default() },
        file: None,
    });
    assert_ne!(d.layouts[0].page.paper, d.page_setups[0].page.paper, "differs from the layout");
    let text = String::from_utf8(write(&d, "made.dxf").unwrap()).unwrap();
    let classes = all_records(&text);
    assert!(classes.iter().any(|(k, g)| k == "CLASS" && group(g, 1) == Some("PLOTSETTINGS")), "the class is declared");
    let saved = records(&text);
    assert_eq!(saved.len(), 2);
    let g = &saved[0].1;
    assert_eq!(group(g, 1), Some("A1 1-100"));
    assert_eq!(group(g, 2), Some("CADCraft PDF"));
    assert_eq!(group(g, 4), Some("ISO_A1_(594.00_x_841.00_MM)"));
    assert_eq!(group(g, 70).unwrap().parse::<i64>().unwrap() & 1024, 0, "a layout setup is not ModelType");
    assert_eq!(group(&saved[1].1, 70).unwrap().parse::<i64>().unwrap() & 1024, 1024, "a Model setup is ModelType");
    let back = read(text.as_bytes(), "made.dxf").unwrap();
    assert_eq!(summary(&back), summary(&d));
    assert_eq!((back.page_setups[0].page.width_mm, back.page_setups[0].page.height_mm), (594.0, 841.0));
}

#[test]
fn named_page_setups_with_the_same_name_are_all_kept() {
    let objects = format!(
        "0\nDICTIONARY\n5\nFFF00\n330\n{{root}}\n100\nAcDbDictionary\n281\n1\n3\nSame\n350\nFFF01\n3\nSame\n350\nFFF02\n{}{}",
        plot_settings("FFF01", "FFF00", "Same", "DWG To PDF.pc3", "ISO_A3_(297.00_x_420.00_MM)", 688, ["", ""]),
        plot_settings("FFF02", "FFF00", "Same", "none_device", "ISO_A4_(210.00_x_297.00_MM)", 688, ["", ""]),
    );
    let src = with_objects(&new_drawing_text(), &objects);
    let d = read(src.as_bytes(), "dup.dxf").unwrap();
    assert_eq!(
        d.page_setups.iter().map(|s| (s.name.as_str(), s.page.device.as_str())).collect::<Vec<_>>(),
        [("Same", "DWG To PDF.pc3"), ("Same", "None")]
    );
    for edited in [false, true] {
        let mut d = d.clone();
        if edited {
            d.page_setups[1].page.scale = 0.5;
        }
        let text = String::from_utf8(write(&d, "dup.dxf").unwrap()).unwrap();
        assert_eq!(records(&text).iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["Same", "Same"], "edited: {edited}");
        let back = read(text.as_bytes(), "dup.dxf").unwrap();
        // The edit went to the second object (matched by handle, not by name).
        let got: Vec<(&str, f64)> = back.page_setups.iter().map(|s| (s.page.device.as_str(), s.page.scale)).collect();
        assert_eq!(got, [("DWG To PDF.pc3", 0.01), ("None", if edited { 0.5 } else { 0.01 })], "edited: {edited}");
    }
}

#[test]
fn a_rename_onto_an_existing_name_keeps_both_setups() {
    let mut d = read(source().as_bytes(), "source.dxf").unwrap();
    d.page_setups[0].name = "Model draft".into();
    let text = String::from_utf8(write(&d, "renamed.dxf").unwrap()).unwrap();
    assert_eq!(records(&text).iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["Model draft", "Model draft"]);
    let back = read(text.as_bytes(), "renamed.dxf").unwrap();
    let got: Vec<(&str, bool, &str)> = back.page_setups.iter().map(|s| (s.name.as_str(), s.model, s.page.device.as_str())).collect();
    assert_eq!(got, [("Model draft", false, "DWG To PDF.pc3"), ("Model draft", true, "None")]);
}

#[test]
fn a_plotsettings_object_without_its_subclass_stays_as_read() {
    // Listed in the dictionary, but no AcDbPlotSettings subclass: not a setup CADCraft reads.
    let odd = "0\nPLOTSETTINGS\n5\nFFF03\n330\nFFF00\n100\nAcDbOddSettings\n1\nOdd\n90\n42\n";
    let objects = format!(
        "0\nDICTIONARY\n5\nFFF00\n330\n{{root}}\n100\nAcDbDictionary\n281\n1\n3\nKept\n350\nFFF01\n3\nOdd\n350\nFFF03\n{}{odd}",
        plot_settings("FFF01", "FFF00", "Kept", "DWG To PDF.pc3", "ISO_A3_(297.00_x_420.00_MM)", 688, ["", ""]),
    );
    let src = with_objects(&new_drawing_text(), &objects);
    let d = read(src.as_bytes(), "odd.dxf").unwrap();
    assert_eq!(d.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Kept"]);
    let want = records(&src).into_iter().find(|r| r.0 == "Odd").unwrap().1;
    for edited in [false, true] {
        let mut d = d.clone();
        if edited {
            d.page_setups[0].page.scale = 0.5;
        }
        let text = String::from_utf8(write(&d, "odd.dxf").unwrap()).unwrap();
        let recs = records(&text);
        let got = &recs.iter().find(|r| r.0 == "Odd").expect("the object is kept").1;
        assert_eq!(from(got, 100), from(&want, 100), "edited: {edited}");
        let keys: Vec<String> = all_records(&text).into_iter().flat_map(|(_, g)| g).filter(|g| g.0 == 3).map(|g| g.1).collect();
        assert!(keys.iter().any(|k| k == "Odd") && keys.iter().any(|k| k == "Kept"), "edited: {edited}: {keys:?}");
    }
}

#[test]
fn plotsettings_objects_the_reader_did_not_take_stay_when_the_setups_change() {
    // Owned by the dictionary but not listed in it, and listed in it but owned by another object:
    // neither is a setup the reader takes.
    let objects = format!(
        "0\nDICTIONARY\n5\nFFF00\n330\n{{root}}\n100\nAcDbDictionary\n281\n1\n3\nKept\n350\nFFF01\n3\nElsewhere\n350\nFFF04\n{}{}{}",
        plot_settings("FFF01", "FFF00", "Kept", "DWG To PDF.pc3", "ISO_A3_(297.00_x_420.00_MM)", 688, ["", ""]),
        plot_settings("FFF03", "FFF00", "Unlisted", "none_device", "ISO_A4_(210.00_x_297.00_MM)", 688, ["", ""]),
        plot_settings("FFF04", "{root}", "Elsewhere", "none_device", "ISO_A4_(210.00_x_297.00_MM)", 688, ["", ""]),
    );
    let src = with_objects(&new_drawing_text(), &objects);
    let d = read(src.as_bytes(), "unlisted.dxf").unwrap();
    assert_eq!(d.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Kept"]);
    let as_read = String::from_utf8(write(&d, "unlisted.dxf").unwrap()).unwrap();
    let unlisted =
        |text: &str| records(text).into_iter().filter(|r| r.0 != "Kept" && r.0 != "Made here").map(|r| from(&r.1, 100)).collect::<Vec<_>>();
    for change in ["edit", "remove", "add"] {
        let mut d = d.clone();
        match change {
            "edit" => d.page_setups[0].page.scale = 0.5,
            "remove" => d.page_setups.clear(),
            _ => d.page_setups.push(NamedPageSetup { name: "Made here".into(), model: false, page: PageSetup::default(), file: None }),
        }
        let text = String::from_utf8(write(&d, "unlisted.dxf").unwrap()).unwrap();
        assert_eq!(unlisted(&text), unlisted(&as_read), "{change}: the object the reader did not take is saved as when nothing changed");
    }
}

#[test]
fn named_page_setups_are_not_read_without_a_named_object_dictionary() {
    // The OBJECTS section starts with an XRECORD, so it has no named object dictionary (DXF
    // Reference: the first object is the root dictionary): the setups are not read, and a save
    // writes no copy of them.
    let src = source().replacen("2\nOBJECTS\n", "2\nOBJECTS\n0\nXRECORD\n5\nFFF30\n330\n0\n100\nAcDbXrecord\n280\n1\n1\nfirst\n", 1);
    let d = read(src.as_bytes(), "no_root.dxf").unwrap();
    assert!(d.page_setups.is_empty());
    let text = String::from_utf8(write(&d, "no_root.dxf").unwrap()).unwrap();
    for name in ["A3 for checking", "Model draft"] {
        let count = |t: &str| records(t).iter().filter(|r| r.0 == name).count();
        assert!(count(&text) <= count(&src), "{name}: {} copies saved", count(&text));
    }
    assert!(key_count(&text) <= key_count(&src));
}

#[test]
fn a_page_setup_made_in_cadcraft_joins_a_dictionary_with_a_default_before_its_default() {
    // A dictionary with a default (ACDBDICTIONARYWDFLT) is not read; a setup made in CADCraft
    // goes in among its entries, before its AcDbDictionaryWithDefault groups.
    let objects = format!(
        "0\nACDBDICTIONARYWDFLT\n5\nFFF00\n330\n{{root}}\n100\nAcDbDictionary\n281\n1\n3\nOld\n350\nFFF01\n\
         100\nAcDbDictionaryWithDefault\n340\nFFF01\n{}",
        plot_settings("FFF01", "FFF00", "Old", "DWG To PDF.pc3", "ISO_A3_(297.00_x_420.00_MM)", 688, ["", ""]),
    );
    let src = with_objects(&new_drawing_text(), &objects);
    let mut d = read(src.as_bytes(), "wdflt.dxf").unwrap();
    assert!(d.page_setups.is_empty());
    d.page_setups.push(NamedPageSetup { name: "Made here".into(), model: false, page: PageSetup::default(), file: None });
    let text = String::from_utf8(write(&d, "wdflt.dxf").unwrap()).unwrap();
    assert_eq!(key_count(&text), 1);
    assert_eq!(records(&text).iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["Old", "Made here"]);
    let recs = all_records(&text);
    let root = &recs.iter().find(|(k, _)| k == "DICTIONARY").unwrap().1;
    let entry = root.windows(2).find(|w| w[0] == (3, "ACAD_PLOTSETTINGS".to_string())).map(|w| w[1].1.clone()).unwrap();
    let dict =
        &recs.iter().find(|(k, g)| k == "ACDBDICTIONARYWDFLT" && group(g, 5) == Some(entry.as_str())).expect("the dictionary keeps its kind").1;
    let at = |g: (i32, &str)| dict.iter().position(|x| x.0 == g.0 && x.1 == g.1).unwrap_or_else(|| panic!("{g:?} in {dict:?}"));
    assert!(at((3, "Made here")) < at((100, "AcDbDictionaryWithDefault")), "{dict:?}");
}

#[test]
fn an_object_listed_twice_is_one_setup_and_keeps_both_entries() {
    let objects = format!(
        "0\nDICTIONARY\n5\nFFF00\n330\n{{root}}\n100\nAcDbDictionary\n281\n1\n3\nFirst\n350\nFFF01\n3\nSecond\n350\nFFF01\n{}",
        plot_settings("FFF01", "FFF00", "First", "DWG To PDF.pc3", "ISO_A3_(297.00_x_420.00_MM)", 688, ["", ""]),
    );
    let src = with_objects(&new_drawing_text(), &objects);
    let d = read(src.as_bytes(), "twice.dxf").unwrap();
    assert_eq!(d.page_setups.len(), 1);
    let keys = |text: &str| -> Vec<String> {
        let recs = all_records(text);
        let dict = recs.iter().find(|(k, g)| k == "DICTIONARY" && g.iter().any(|x| x.0 == 3 && (x.1 == "First" || x.1 == "Second"))).unwrap();
        dict.1.iter().filter(|x| x.0 == 3).map(|x| x.1.clone()).collect()
    };
    for edited in [false, true] {
        let mut d = d.clone();
        if edited {
            d.page_setups[0].page.scale = 0.5;
        }
        let text = String::from_utf8(write(&d, "twice.dxf").unwrap()).unwrap();
        assert_eq!(keys(&text), ["First", "Second"], "edited: {edited}");
        assert_eq!(records(&text).len(), 1, "edited: {edited}");
    }
    // Removed: both entries go with the object.
    let mut d = d.clone();
    d.page_setups.clear();
    let text = String::from_utf8(write(&d, "twice.dxf").unwrap()).unwrap();
    assert!(records(&text).is_empty());
    assert!(!text.contains("First") && !text.contains("Second"));
}

#[test]
fn a_model_setup_made_a_layout_one_loses_model_type() {
    let mut d = read(source().as_bytes(), "source.dxf").unwrap();
    d.page_setups[1].model = false;
    let text = String::from_utf8(write(&d, "kind.dxf").unwrap()).unwrap();
    let saved = records(&text);
    assert_eq!(group(&saved[1].1, 70).unwrap().parse::<i64>().unwrap() & 1024, 0);
    let back = read(text.as_bytes(), "kind.dxf").unwrap();
    assert_eq!(back.page_setups.iter().map(|s| s.model).collect::<Vec<_>>(), [false, false]);
}

#[test]
fn a_model_kind_change_survives_a_reopen_for_a_setup_read_with_group_70() {
    // Both setups carry a group 70; flip each one's Model kind, alone and together with an edit
    // that changes other flag bits (the kept 70 rewritten through the merge mask).
    let src = source();
    let read_back = read(src.as_bytes(), "source.dxf").unwrap();
    for (index, setup) in read_back.page_setups.iter().enumerate() {
        let (name, own) = &records(&src)[index];
        assert_eq!(name, &setup.name);
        assert!(group(own, 70).is_some(), "{name}");
        for edited in [false, true] {
            let mut d = read_back.clone();
            d.page_setups[index].model = !setup.model;
            if edited {
                let page = &mut d.page_setups[index].page;
                page.lineweights = !page.lineweights;
                page.center = !page.center;
            }
            let text = String::from_utf8(write(&d, "kind.dxf").unwrap()).unwrap();
            let back = read(text.as_bytes(), "kind.dxf").unwrap();
            let again = &back.page_setups[index];
            assert_ne!(again.model, setup.model, "{} edited {edited}", setup.name);
            assert_eq!(
                (again.page.lineweights, again.page.center),
                (d.page_setups[index].page.lineweights, d.page_setups[index].page.center),
                "{} edited {edited}",
                setup.name
            );
        }
    }
}

#[test]
fn a_kept_plotsettings_class_is_written_once() {
    let class = "0\nCLASS\n1\nPLOTSETTINGS\n2\nAcDbPlotSettings\n3\nObjectDBX Classes\n90\n1025\n280\n0\n281\n0\n";
    let src = source().replacen("2\nCLASSES\n", &format!("2\nCLASSES\n{class}"), 1);
    assert!(src.contains(class));
    let classes = |text: &str| all_records(text).iter().filter(|(k, g)| k == "CLASS" && group(g, 1) == Some("PLOTSETTINGS")).count();
    let mut d = read(src.as_bytes(), "class.dxf").unwrap();
    for edited in [false, true] {
        if edited {
            d.page_setups[0].page.scale = 0.5;
        }
        let text = String::from_utf8(write(&d, "class.dxf").unwrap()).unwrap();
        assert_eq!(classes(&text), 1, "edited: {edited}");
    }
}

#[test]
fn a_setup_whose_whole_page_is_replaced_keeps_its_name() {
    let mut d = read(source().as_bytes(), "source.dxf").unwrap();
    d.page_setups[0].page = PageSetup { device: "CADCraft PDF".into(), ..PageSetup::default() };
    let text = String::from_utf8(write(&d, "page.dxf").unwrap()).unwrap();
    let saved = &records(&text)[0].1;
    assert_eq!(group(saved, 1), Some("A3 for checking"));
    assert_eq!(group(saved, 2), Some("CADCraft PDF"));
    // Groups CADCraft doesn't model stay as the file had them, however the page was built. The plot
    // offset (46, 47) is modelled, so it is the new page's: none here.
    assert_eq!((group(saved, 6), group(saved, 46), group(saved, 47)), (Some("Named view"), Some("0.0"), Some("0.0")));
    // And so do its plot flags CADCraft doesn't model (A3 has 32 and 512).
    assert_eq!(group(saved, 70).unwrap().trim().parse::<i64>().unwrap() & (32 | 512), 32 | 512);
    assert_foreign_data_kept(&text, "page replaced");
    let back = read(text.as_bytes(), "page.dxf").unwrap();
    assert_eq!(back.page_setups[0].page.device, "CADCraft PDF");
}

#[test]
fn an_edit_keeps_hard_owner_entries() {
    let src = source().replace("350\nFFF01\n3\nModel draft\n350\nFFF02\n", "360\nFFF01\n3\nModel draft\n360\nFFF02\n");
    let mut d = read(src.as_bytes(), "hard.dxf").unwrap();
    d.page_setups[0].page.scale = 0.5;
    let text = String::from_utf8(write(&d, "hard.dxf").unwrap()).unwrap();
    let recs = all_records(&text);
    let root = &recs.iter().find(|(k, _)| k == "DICTIONARY").unwrap().1;
    let entry = root.windows(2).find(|w| w[0] == (3, "ACAD_PLOTSETTINGS".to_string())).map(|w| w[1].1.clone()).unwrap();
    let codes: Vec<i32> = by_handle(&recs, &entry).windows(2).filter(|w| w[0].0 == 3).map(|w| w[1].0).collect();
    assert_eq!(codes, [360, 360]);
}

#[test]
fn a_setup_whose_object_is_not_kept_is_written_once() {
    // Handle 0 is no handle for the kept data: the object is not kept as read, so its setup is
    // written as a new object, in place of its old entry.
    let objects = format!(
        "0\nDICTIONARY\n5\nFFF00\n330\n{{root}}\n100\nAcDbDictionary\n281\n1\n3\nKept\n350\nFFF01\n3\nZero\n350\n0\n{}{}",
        plot_settings("FFF01", "FFF00", "Kept", "DWG To PDF.pc3", "ISO_A3_(297.00_x_420.00_MM)", 688, ["", ""]),
        plot_settings("0", "FFF00", "Zero", "none_device", "ISO_A4_(210.00_x_297.00_MM)", 688, ["", ""]),
    );
    let src = with_objects(&new_drawing_text(), &objects);
    let d = read(src.as_bytes(), "zero.dxf").unwrap();
    let mut text = String::from_utf8(write(&d, "zero.dxf").unwrap()).unwrap();
    for pass in 0..2 {
        let keys: Vec<String> = all_records(&text).into_iter().flat_map(|(_, g)| g).filter(|g| g.0 == 3 && g.1 == "Zero").map(|g| g.1).collect();
        assert!(keys.len() <= 1, "pass {pass}: {keys:?}");
        assert!(records(&text).iter().filter(|r| r.0 == "Zero").count() <= 1, "pass {pass}");
        let back = read(text.as_bytes(), "zero.dxf").unwrap();
        assert_eq!(summary(&back), summary(&d), "pass {pass}");
        text = String::from_utf8(write(&back, "zero.dxf").unwrap()).unwrap();
    }
}

#[test]
fn a_new_setup_gets_a_handle_of_its_own_next_to_the_largest_and_smallest_ones() {
    let objects = format!(
        "0\nDICTIONARY\n5\nFFF00\n330\n{{root}}\n100\nAcDbDictionary\n281\n1\n3\nKept\n350\nFFF01\n3\nMax\n350\nFFFFFFFFFFFFFFFF\n3\nOne\n350\n1\n{}\
         0\nXRECORD\n5\nFFFFFFFFFFFFFFFF\n330\nFFF00\n100\nAcDbXrecord\n280\n1\n1\nlargest\n\
         0\nXRECORD\n5\n1\n330\nFFF00\n100\nAcDbXrecord\n280\n1\n1\nsmallest\n",
        plot_settings("FFF01", "FFF00", "Kept", "DWG To PDF.pc3", "ISO_A3_(297.00_x_420.00_MM)", 688, ["", ""]),
    );
    let src = with_objects(&new_drawing_text(), &objects);
    let mut d = read(src.as_bytes(), "max.dxf").unwrap();
    d.page_setups.push(NamedPageSetup { name: "Made here".into(), model: false, page: PageSetup::default(), file: None });
    let text = String::from_utf8(write(&d, "max.dxf").unwrap()).unwrap();
    let recs = all_records(&text);
    let handles: Vec<&str> = recs.iter().filter_map(|(_, g)| group(g, 5)).collect();
    let unique: std::collections::HashSet<&str> = handles.iter().copied().collect();
    assert_eq!(unique.len(), handles.len(), "every handle once");
    assert!(recs.iter().any(|(k, g)| k == "XRECORD" && group(g, 1) == Some("largest")));
    assert!(recs.iter().any(|(k, g)| k == "XRECORD" && group(g, 1) == Some("smallest")));
    assert_eq!(records(&text).iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["Kept", "Made here"]);
}

#[test]
fn a_plotsettings_subclass_with_trailing_space_stays_as_read() {
    let src = source().replacen("100\nAcDbPlotSettings\n1\nA3 for checking", "100\nAcDbPlotSettings \n1\nA3 for checking", 1);
    let d = read(src.as_bytes(), "space.dxf").unwrap();
    assert_eq!(d.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Model draft"]);
    let text = String::from_utf8(write(&d, "space.dxf").unwrap()).unwrap();
    let want = records(&src).into_iter().find(|r| r.0 == "A3 for checking").unwrap().1;
    let got = records(&text).into_iter().find(|r| r.0 == "A3 for checking").expect("kept").1;
    assert_eq!(from(&got, 1), from(&want, 1));
}

#[test]
fn a_shade_plot_handle_the_save_does_not_write_is_dropped() {
    // A drawing without the kept data writes the setups as objects of its own. A shade-plot
    // handle the file doesn't have names nothing, even when the save writes an object with it:
    // here the handle the save gives "Model draft".
    let mut plain = read(source().as_bytes(), "source.dxf").unwrap();
    plain.foreign = Default::default();
    let text = String::from_utf8(write(&plain, "plain.dxf").unwrap()).unwrap();
    let taken = group(&records(&text)[1].1, 5).unwrap().to_string();
    assert!(!all_records(&source()).iter().any(|(_, g)| group(g, 5) == Some(taken.as_str())), "{taken} is not a handle of the file");
    let src = source().replacen("149\n0.0\n1001\nTESTAPP", &format!("149\n0.0\n333\n{taken}\n1001\nTESTAPP"), 1);
    let mut d = read(src.as_bytes(), "shade.dxf").unwrap();
    assert!(d.page_setups[0].page.file_plot_settings.as_ref().unwrap().tags.iter().any(|t| t.code == 333));
    d.foreign = Default::default();
    let text = String::from_utf8(write(&d, "shade.dxf").unwrap()).unwrap();
    let saved = records(&text);
    assert_eq!(saved.len(), 2);
    assert!(saved.iter().all(|(_, g)| group(g, 333).is_none()), "{saved:?}");
}

#[test]
fn a_setup_whose_handle_an_entity_has_is_written_as_its_own_object() {
    // The file gives a PLOTSETTINGS object the handle of an entity: the object is not kept as
    // read, so its setup is written as a new object, and no entry names the entity.
    let point = "0\nPOINT\n5\nFFF05\n100\nAcDbEntity\n8\n0\n100\nAcDbPoint\n10\n1.0\n20\n2.0\n30\n0.0\n";
    let objects = format!(
        "0\nDICTIONARY\n5\nFFF00\n330\n{{root}}\n100\nAcDbDictionary\n281\n1\n3\nKept\n350\nFFF01\n3\nShared\n350\nFFF05\n{}{}",
        plot_settings("FFF01", "FFF00", "Kept", "DWG To PDF.pc3", "ISO_A3_(297.00_x_420.00_MM)", 688, ["", ""]),
        plot_settings("FFF05", "FFF00", "Shared", "none_device", "ISO_A4_(210.00_x_297.00_MM)", 688, ["", ""]),
    );
    let src = with_objects(&new_drawing_text().replacen("2\nENTITIES\n", &format!("2\nENTITIES\n{point}"), 1), &objects);
    let d = read(src.as_bytes(), "shared.dxf").unwrap();
    assert_eq!(d.model.len(), 1, "the point is read");
    assert_eq!(d.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Kept", "Shared"]);
    let text = String::from_utf8(write(&d, "shared.dxf").unwrap()).unwrap();
    let recs = all_records(&text);
    let root = &recs.iter().find(|(k, _)| k == "DICTIONARY").unwrap().1;
    let entry = root.windows(2).find(|w| w[0] == (3, "ACAD_PLOTSETTINGS".to_string())).map(|w| w[1].1.clone()).unwrap();
    let dict = by_handle(&recs, &entry);
    let named: Vec<String> = dict
        .windows(2)
        .filter(|w| w[0].0 == 3)
        .map(|w| recs.iter().find(|(_, g)| group(g, 5) == Some(w[1].1.as_str())).map_or("-".to_string(), |r| r.0.clone()))
        .collect();
    assert_eq!(named, ["PLOTSETTINGS", "PLOTSETTINGS"], "{dict:?}");
    let back = read(text.as_bytes(), "shared.dxf").unwrap();
    assert_eq!(summary(&back), summary(&d));
}

#[test]
fn a_setup_given_another_setups_page_is_saved_with_it() {
    // "Model draft" has values of its own: group 6, which CADCraft doesn't model, and the plot
    // offset (46, 47).
    let src = source();
    let at = src.find("1\nModel draft\n2\n").unwrap();
    let own = src[at..].replacen("6\nNamed view\n", "6\nOther view\n", 1).replacen("46\n1.5\n47\n2.5\n", "46\n3.5\n47\n4.5\n", 1);
    let mut d = read(format!("{}{own}", &src[..at]).as_bytes(), "source.dxf").unwrap();
    d.page_setups[0].page = d.page_setups[1].page.clone();
    let text = String::from_utf8(write(&d, "copied.dxf").unwrap()).unwrap();
    let back = read(text.as_bytes(), "copied.dxf").unwrap();
    let got: Vec<(&str, &str, &str)> = back.page_setups.iter().map(|s| (s.name.as_str(), s.page.device.as_str(), s.page.paper.as_str())).collect();
    assert_eq!(got, [("A3 for checking", "None", "ISO A4 (210.00 x 297.00 MM)"), ("Model draft", "None", "ISO A4 (210.00 x 297.00 MM)")]);
    // Its own groups CADCraft doesn't model and its foreign data stay; the plot offset (46, 47) is
    // part of the page it was given.
    let saved = &records(&text)[0].1;
    assert_eq!((group(saved, 6), group(saved, 46), group(saved, 47)), (Some("Named view"), Some("3.5"), Some("4.5")));
    assert_foreign_data_kept(&text, "copied page");
}

/// `source()` with "Model draft" given baselines of its own that differ from those of "A3 for
/// checking": the paper size the other way round with no rotation (the same sheet), standard
/// scale 27 where A3 has 26 (both at 1:100), and its own group 6 and plot offset (46, 47). Their plot flags
/// already differ (688 and 1168).
fn source_with_other_baselines() -> String {
    let src = source();
    let a3 = src.find("1\nA3 for checking\n2\n").unwrap();
    let model = src.find("1\nModel draft\n2\n").unwrap();
    let ours = src[a3..model].replacen("75\n0\n", "75\n26\n", 1);
    let theirs = src[model..]
        .replacen("6\nNamed view\n", "6\nOther view\n", 1)
        .replacen("44\n297.0\n45\n420.0\n46\n1.5\n47\n2.5\n", "44\n420.0\n45\n297.0\n46\n3.5\n47\n4.5\n", 1)
        .replacen("73\n1\n", "73\n0\n", 1)
        .replacen("75\n0\n", "75\n27\n", 1);
    format!("{}{ours}{theirs}", &src[..a3])
}

#[test]
fn a_page_copied_between_setups_keeps_every_baseline_of_its_own() {
    let mut d = read(source_with_other_baselines().as_bytes(), "baselines.dxf").unwrap();
    let (a3, model) = (&d.page_setups[0].page, &d.page_setups[1].page);
    assert_eq!((a3.file_plot_flags, a3.file_standard_scale, a3.file_paper), (Some(688), Some((26, 0.01)), Some((297.0, 420.0, 1))));
    assert_eq!((model.file_plot_flags, model.file_standard_scale, model.file_paper), (Some(1168), Some((27, 0.01)), Some((420.0, 297.0, 0))));
    assert_eq!((a3.width_mm, a3.height_mm, a3.landscape), (model.width_mm, model.height_mm, model.landscape));
    d.page_setups[0].page = d.page_setups[1].page.clone();
    let text = String::from_utf8(write(&d, "baselines.dxf").unwrap()).unwrap();
    let (_, saved) = records(&text).into_iter().find(|(n, _)| n == "A3 for checking").unwrap();
    let flags: i64 = group(&saved, 70).unwrap().trim().parse().unwrap();
    // Bits CADCraft doesn't model (32, 512) are A3's; ModelType follows the setup (a layout one).
    assert_eq!(flags & (32 | 512 | 1024), 32 | 512, "{saved:?}");
    // A3's paper convention (portrait size, a quarter turn), standard scale and own groups; the plot
    // offset (46, 47) is part of the page it was given.
    assert_eq!([44, 45, 73, 75].map(|c| group(&saved, c)), [Some("297.0"), Some("420.0"), Some("1"), Some("26")]);
    assert_eq!([6, 46, 47].map(|c| group(&saved, c)), [Some("Named view"), Some("3.5"), Some("4.5")]);
    let back = read(text.as_bytes(), "baselines.dxf").unwrap();
    let page = &back.page_setups[0].page;
    assert_eq!(
        (page.file_plot_flags.map(|f| f & (32 | 512)), page.file_standard_scale, page.file_paper),
        (Some(32 | 512), Some((26, 0.01)), Some((297.0, 420.0, 1)))
    );
    assert_eq!((page.device.as_str(), page.paper.as_str(), page.landscape), ("None", "ISO A4 (210.00 x 297.00 MM)", true));
}

#[test]
fn a_copied_page_brings_its_paper_convention_and_standard_scale_where_the_setups_do_not_fit() {
    // "Model draft" is ISO A4 turned (stored 297 x 210, no rotation) at a standard 1:50; A3 keeps
    // its own sheet and 1:100, which don't describe that page.
    let src = source_with_other_baselines();
    let at = src.find("1\nModel draft\n2\n").unwrap();
    let theirs = src[at..]
        .replacen("44\n420.0\n45\n297.0\n", "44\n297.0\n45\n210.0\n", 1)
        .replacen("143\n100.0\n", "143\n50.0\n", 1)
        .replacen("75\n27\n", "75\n25\n", 1)
        .replacen("147\n0.01\n", "147\n0.02\n", 1);
    let mut d = read(format!("{}{theirs}", &src[..at]).as_bytes(), "fit.dxf").unwrap();
    assert_eq!((d.page_setups[1].page.file_paper, d.page_setups[1].page.file_standard_scale), (Some((297.0, 210.0, 0)), Some((25, 0.02))));
    d.page_setups[0].page = d.page_setups[1].page.clone();
    let text = String::from_utf8(write(&d, "fit.dxf").unwrap()).unwrap();
    let (_, saved) = records(&text).into_iter().find(|(n, _)| n == "A3 for checking").unwrap();
    assert_eq!([44, 45, 73, 75].map(|c| group(&saved, c)), [Some("297.0"), Some("210.0"), Some("0"), Some("25")]);
    let flags: i64 = group(&saved, 70).unwrap().trim().parse().unwrap();
    assert_eq!(flags & (16 | 32 | 512 | 1024), 16 | 32 | 512, "{saved:?}");
    let page = &read(text.as_bytes(), "fit.dxf").unwrap().page_setups[0].page;
    assert_eq!((page.file_paper, page.file_standard_scale), (Some((297.0, 210.0, 0)), Some((25, 0.02))));
}

#[test]
fn a_page_without_one_of_its_baselines_gets_it_back() {
    // "Model draft" with a plot flag CADCraft doesn't model (8) besides its other baselines: a page
    // that lost one of them (as a page built anew has none) is written as read all the same.
    let src = source_with_other_baselines();
    let at = src.find("1\nModel draft\n2\n").unwrap();
    let src = format!("{}{}", &src[..at], src[at..].replacen("70\n1168\n", "70\n1176\n", 1));
    let read_model = from(&records(&src).into_iter().find(|(n, _)| n == "Model draft").unwrap().1, 100);
    let clear: [fn(&mut PageSetup); 4] =
        [|p| p.file_plot_settings = None, |p| p.file_paper = None, |p| p.file_plot_flags = None, |p| p.file_standard_scale = None];
    for (i, clear) in clear.iter().enumerate() {
        let mut d = read(src.as_bytes(), "lost.dxf").unwrap();
        clear(&mut d.page_setups[1].page);
        let text = String::from_utf8(write(&d, "lost.dxf").unwrap()).unwrap();
        let (_, saved) = records(&text).into_iter().find(|(n, _)| n == "Model draft").unwrap();
        assert_eq!(from(&saved, 100), read_model, "baseline {i}");
    }
}

/// `source_with_other_baselines()` with A3's group 70 (688) replaced by `flags` (none: no group
/// 70), its group 75 by `code` and, when `one_to_one`, its scale by 1:1; "Model draft" plotting at
/// a standard scale given as (group 143, group 75, group 147).
fn standard_scale_source(flags: Option<&str>, code: &str, one_to_one: bool, (per, standard, factor): (&str, &str, &str)) -> String {
    let src = source_with_other_baselines();
    let (a3, model) = (src.find("1\nA3 for checking\n2\n").unwrap(), src.find("1\nModel draft\n2\n").unwrap());
    let mut ours = src[a3..model].replacen("70\n688\n", &flags.map_or(String::new(), |f| format!("70\n{f}\n")), 1).replacen(
        "75\n26\n",
        &format!("75\n{code}\n"),
        1,
    );
    if one_to_one {
        ours = ours.replacen("143\n100.0\n", "143\n1.0\n", 1).replacen("147\n0.01\n", "147\n1.0\n", 1);
    }
    let theirs = src[model..].replacen("143\n100.0\n", &format!("143\n{per}\n"), 1).replacen("75\n27\n", &format!("75\n{standard}\n"), 1).replacen(
        "147\n0.01\n",
        &format!("147\n{factor}\n"),
        1,
    );
    format!("{}{ours}{theirs}", &src[..a3])
}

#[test]
fn a_copied_standard_scale_sets_the_standard_scale_flag_its_setup_did_not_have() {
    // A3 plots at a custom scale, its flag 16 clear (672) or with no group 70 at all; "Model
    // draft" at a standard 1:50 (25).
    for flags in [Some("672"), None] {
        let src = standard_scale_source(flags, "26", false, ("50.0", "25", "0.02"));
        let mut d = read(src.as_bytes(), "flag.dxf").unwrap();
        assert_eq!((d.page_setups[0].page.file_standard_scale, d.page_setups[1].page.file_standard_scale), (None, Some((25, 0.02))));
        d.page_setups[0].page = d.page_setups[1].page.clone();
        let text = String::from_utf8(write(&d, "flag.dxf").unwrap()).unwrap();
        let (_, saved) = records(&text).into_iter().find(|(n, _)| n == "A3 for checking").unwrap();
        let written: i64 = group(&saved, 70).unwrap().trim().parse().unwrap();
        // The standard scale flag goes with the standard scale; A3's other bits stay its own.
        assert_eq!((written & (16 | 32 | 512 | 1024), group(&saved, 75)), (16 | 32 | 512, Some("25")), "{flags:?}: {saved:?}");
        let page = &read(text.as_bytes(), "flag.dxf").unwrap().page_setups[0].page;
        assert_eq!((page.scale, page.file_standard_scale), (0.02, Some((25, 0.02))), "{flags:?}");
    }
}

#[test]
fn a_copied_standard_scale_replaces_a_group_75_kept_while_the_flag_was_off() {
    // A3 plots at 1:1 with a group 75 a reader doesn't take as a standard scale: its flag 16 clear
    // (672) or no group 70 (26, or 0: scaled to fit once the flag is on), or the flag on with a
    // code outside 1-32 (40). "Model draft" plots at a standard 1:1 (code 16), which a save makes
    // A3's.
    for (flags, code) in [(Some("672"), "26"), (Some("672"), "0"), (None, "26"), (None, "0"), (Some("688"), "40")] {
        let mut d = read(standard_scale_source(flags, code, true, ("1.0", "16", "1.0")).as_bytes(), "one.dxf").unwrap();
        assert_eq!((d.page_setups[0].page.file_standard_scale, d.page_setups[1].page.file_standard_scale), (None, Some((16, 1.0))));
        d.page_setups[0].page = d.page_setups[1].page.clone();
        let text = String::from_utf8(write(&d, "one.dxf").unwrap()).unwrap();
        let (_, saved) = records(&text).into_iter().find(|(n, _)| n == "A3 for checking").unwrap();
        assert_eq!(group(&saved, 75), Some("16"), "{flags:?} {code}: {saved:?}");
        let page = &read(text.as_bytes(), "one.dxf").unwrap().page_setups[0].page;
        assert_eq!((page.scale, page.scale_to_fit, page.file_standard_scale), (1.0, false, Some((16, 1.0))), "{flags:?} {code}");
    }
}

#[test]
fn a_kept_group_75_the_flag_already_read_as_nothing_stays_as_read() {
    // A3 has flag 16 on and a group 75 outside 1-32 at 1:1: no standard scale. An edit that
    // doesn't touch its scale keeps that pair as the file had it.
    let mut d = read(standard_scale_source(Some("688"), "40", true, ("100.0", "27", "0.01")).as_bytes(), "kept.dxf").unwrap();
    assert_eq!((d.page_setups[0].page.scale, d.page_setups[0].page.file_standard_scale), (1.0, None));
    d.page_setups[0].page.device = "CADCraft PDF".into();
    let text = String::from_utf8(write(&d, "kept.dxf").unwrap()).unwrap();
    let (_, saved) = records(&text).into_iter().find(|(n, _)| n == "A3 for checking").unwrap();
    assert_eq!((group(&saved, 70), group(&saved, 75)), (Some("688"), Some("40")), "{saved:?}");
}

#[test]
fn a_setup_made_from_another_setups_page_is_a_copy_of_it() {
    // A setup made in CADCraft has no object of its own: it is written with all of the page it
    // was given, the groups CADCraft doesn't model and the baselines of the object read with it
    // included (as a new page setup based on an existing one starts as a copy of it).
    let mut d = read(source_with_other_baselines().as_bytes(), "copy.dxf").unwrap();
    let page = d.page_setups[1].page.clone();
    d.page_setups.push(NamedPageSetup { name: "Copy".into(), model: true, page, file: None });
    let text = String::from_utf8(write(&d, "copy.dxf").unwrap()).unwrap();
    let (_, copy) = records(&text).into_iter().find(|(n, _)| n == "Copy").unwrap();
    assert_eq!(group(&copy, 70), Some("1168"));
    assert_eq!([44, 45, 73, 75].map(|c| group(&copy, c)), [Some("420.0"), Some("297.0"), Some("0"), Some("27")]);
    assert_eq!([6, 46, 47].map(|c| group(&copy, c)), [Some("Other view"), Some("3.5"), Some("4.5")]);
    let back = read(text.as_bytes(), "copy.dxf").unwrap();
    assert_eq!(
        back.page_setups.iter().map(|s| (s.name.as_str(), s.model)).collect::<Vec<_>>(),
        [("A3 for checking", false), ("Model draft", true), ("Copy", true)]
    );
    // Model draft itself is written as read.
    let (_, model) = records(&text).into_iter().find(|(n, _)| n == "Model draft").unwrap();
    let (_, read_model) = records(&source_with_other_baselines()).into_iter().find(|(n, _)| n == "Model draft").unwrap();
    assert_eq!(from(&model, 100), from(&read_model, 100));
}

#[test]
fn a_setup_read_without_its_flags_can_be_made_a_model_one() {
    // "A3 for checking" without group 70: a layout setup.
    let src = source();
    let at = src.find("1\nA3 for checking\n2\n").unwrap();
    let src = format!("{}{}", &src[..at], src[at..].replacen("70\n688\n", "", 1));
    let mut d = read(src.as_bytes(), "flags.dxf").unwrap();
    assert!(!d.page_setups[0].model);
    d.page_setups[0].model = true;
    let text = String::from_utf8(write(&d, "flags.dxf").unwrap()).unwrap();
    let back = read(text.as_bytes(), "flags.dxf").unwrap();
    assert_eq!(back.page_setups.iter().map(|s| s.model).collect::<Vec<_>>(), [true, true]);
    // Group 70 goes where the reference order has it: before group 72.
    let (_, a3) = records(&text).into_iter().find(|(n, _)| n == "A3 for checking").unwrap();
    let at = |code| a3.iter().position(|g| g.0 == code);
    assert!(at(70).is_some() && at(70) < at(72), "{a3:?}");
    assert_eq!(a3.iter().filter(|g| g.0 == 70).count(), 1, "{a3:?}");
}

#[test]
fn a_setup_keeps_its_paper_units() {
    // Explicit inches, explicit millimetres and inherited (a metric drawing), on a new setup in a
    // new drawing, a new setup in the file's dictionary, and a setup the file had.
    let units = [Some(false), Some(true), None];
    let mut made = Drawing::new_metric();
    for (i, u) in units.iter().enumerate() {
        made.page_setups.push(NamedPageSetup {
            name: format!("New {i}"),
            model: false,
            page: PageSetup { paper_mm: *u, ..PageSetup::default() },
            file: None,
        });
    }
    let text = String::from_utf8(write(&made, "units.dxf").unwrap()).unwrap();
    let back = read(text.as_bytes(), "units.dxf").unwrap();
    assert_eq!(back.page_setups.iter().map(|s| s.page.paper_mm).collect::<Vec<_>>(), units, "new drawing");
    for u in units {
        let mut d = read(source().as_bytes(), "source.dxf").unwrap();
        d.page_setups[0].page.paper_mm = u;
        d.page_setups.push(NamedPageSetup {
            name: "Made here".into(),
            model: false,
            page: PageSetup { paper_mm: u, ..PageSetup::default() },
            file: None,
        });
        let text = String::from_utf8(write(&d, "units.dxf").unwrap()).unwrap();
        let back = read(text.as_bytes(), "units.dxf").unwrap();
        assert_eq!((back.page_setups[0].page.paper_mm, back.page_setups[2].page.paper_mm), (u, u), "{u:?}");
        // The file's xdata stays as it was, whatever CADCraft adds.
        let (_, a3) = records(&text).into_iter().find(|(n, _)| n == "A3 for checking").unwrap();
        assert!(
            from(&a3, 1001).starts_with(&[(1001, "TESTAPP".to_string()), (1000, "kept text".to_string()), (1070, "7".to_string())]),
            "{u:?}: {a3:?}"
        );
    }
}

#[test]
fn an_edited_setup_replaces_a_paper_unit_marker_it_had() {
    // A3 says millimetres twice: group 72 and a CADCraft PSUNITS marker next to other xdata.
    let marker = "1001\nCADCRAFT\n1000\nOther\n1000\nPSUNITS\n1002\n{\n1070\n1\n1002\n}\n";
    let src = source().replacen("1001\nTESTAPP\n1000\nkept text\n1070\n7\n", &format!("1001\nTESTAPP\n1000\nkept text\n1070\n7\n{marker}"), 1);
    let mut d = read(src.as_bytes(), "marker.dxf").unwrap();
    assert_eq!(d.page_setups[0].page.paper_mm, Some(true));
    d.page_setups[0].page.paper_mm = Some(false);
    let text = String::from_utf8(write(&d, "marker.dxf").unwrap()).unwrap();
    let back = read(text.as_bytes(), "marker.dxf").unwrap();
    assert_eq!(back.page_setups[0].page.paper_mm, Some(false));
    let (_, a3) = records(&text).into_iter().find(|(n, _)| n == "A3 for checking").unwrap();
    assert_eq!(a3.iter().filter(|g| *g == &(1000, "PSUNITS".to_string())).count(), 1, "{a3:?}");
    // In the CADCraft xdata the object had, after what it held.
    assert_eq!(from(&a3, 1001)[3..6], [(1001, "CADCRAFT".to_string()), (1000, "Other".to_string()), (1000, "PSUNITS".to_string())], "{a3:?}");
    assert_eq!(a3.iter().filter(|g| g.0 == 1001).count(), 2, "{a3:?}");
}

#[test]
fn an_edited_setup_keeps_millimetres_its_marker_gave() {
    // A3 says inches in group 72 but millimetres in a CADCraft PSUNITS marker: the marker wins.
    let src = source();
    let at = src.find("1\nA3 for checking\n2\n").unwrap();
    let src = format!("{}{}", &src[..at], src[at..].replacen("72\n1\n", "72\n0\n", 1));
    let marker = "1001\nCADCRAFT\n1000\nPSUNITS\n1002\n{\n1070\n1\n1002\n}\n";
    let src = src.replacen("1001\nTESTAPP\n1000\nkept text\n1070\n7\n", &format!("1001\nTESTAPP\n1000\nkept text\n1070\n7\n{marker}"), 1);
    let mut d = read(src.as_bytes(), "mm.dxf").unwrap();
    assert_eq!(d.page_setups[0].page.paper_mm, Some(true));
    d.page_setups[0].page.scale = 0.02;
    let text = String::from_utf8(write(&d, "mm.dxf").unwrap()).unwrap();
    let back = read(text.as_bytes(), "mm.dxf").unwrap();
    assert_eq!((back.page_setups[0].page.paper_mm, back.page_setups[0].page.scale), (Some(true), 0.02));
}

#[test]
fn an_edited_setup_drops_a_paper_unit_marker_it_no_longer_needs() {
    // A3 follows MEASUREMENT by its marker (2) over group 72 = 1, with or without other CADCraft
    // xdata: that stays, and a CADCraft block left empty goes.
    for (other, want) in [("1000\nOther\n", vec![(1001, "CADCRAFT".to_string()), (1000, "Other".to_string())]), ("", vec![])] {
        let marker = format!("1001\nCADCRAFT\n{other}1000\nPSUNITS\n1002\n{{\n1070\n2\n1002\n}}\n");
        let src = source().replacen("1001\nTESTAPP\n1000\nkept text\n1070\n7\n", &format!("1001\nTESTAPP\n1000\nkept text\n1070\n7\n{marker}"), 1);
        let mut d = read(src.as_bytes(), "drop.dxf").unwrap();
        assert_eq!(d.page_setups[0].page.paper_mm, None);
        d.page_setups[0].page.paper_mm = Some(true);
        let text = String::from_utf8(write(&d, "drop.dxf").unwrap()).unwrap();
        let back = read(text.as_bytes(), "drop.dxf").unwrap();
        assert_eq!(back.page_setups[0].page.paper_mm, Some(true));
        let (_, a3) = records(&text).into_iter().find(|(n, _)| n == "A3 for checking").unwrap();
        assert_eq!(from(&a3, 1001)[3..], want, "{a3:?}");
    }
}

#[test]
fn the_first_page_setup_dictionary_of_the_root_is_read() {
    // The root lists a second, empty ACAD_PLOTSETTINGS dictionary after the first.
    let src = source().replacen("3\nACAD_PLOTSETTINGS\n350\nFFF00\n", "3\nACAD_PLOTSETTINGS\n350\nFFF00\n3\nACAD_PLOTSETTINGS\n350\nFFF30\n", 1);
    let at = src.rfind("0\nENDSEC\n0\nEOF\n").unwrap();
    let head = "2\nOBJECTS\n0\nDICTIONARY\n5\n";
    let root = src[src.find(head).unwrap() + head.len()..].lines().next().unwrap().to_string();
    let src = format!("{}0\nDICTIONARY\n5\nFFF30\n330\n{root}\n100\nAcDbDictionary\n281\n1\n{}", &src[..at], &src[at..]);
    let d = read(src.as_bytes(), "two.dxf").unwrap();
    assert_eq!(d.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["A3 for checking", "Model draft"]);
}

#[test]
fn a_setup_listed_with_a_handle_written_another_way_keeps_its_name() {
    // The page setup dictionary lists A3 as "Alias" with a leading zero first, then as itself.
    let src = source().replacen("3\nA3 for checking\n350\nFFF01\n", "3\nAlias\n350\n0FFF01\n3\nA3 for checking\n350\nFFF01\n", 1);
    let mut d = read(src.as_bytes(), "zero.dxf").unwrap();
    assert_eq!(d.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Alias", "Model draft"]);
    // An edit of the other setup rewrites the dictionary: the name stays.
    d.page_setups[1].page.scale = 0.02;
    let text = String::from_utf8(write(&d, "zero.dxf").unwrap()).unwrap();
    let back = read(text.as_bytes(), "zero.dxf").unwrap();
    assert_eq!(back.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Alias", "Model draft"]);
}

#[test]
fn a_setups_name_is_its_key_in_the_page_setup_dictionary() {
    // Another dictionary lists "A3 for checking" under an alias, after the page setup dictionary.
    let alias = "0\nDICTIONARY\n5\nFFF20\n330\n0\n100\nAcDbDictionary\n281\n1\n3\nAlias\n350\nFFF01\n";
    let src = source().replacen("1\nhello\n", &format!("1\nhello\n{alias}"), 1);
    let d = read(src.as_bytes(), "alias.dxf").unwrap();
    assert_eq!(d.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["A3 for checking", "Model draft"]);
}

#[test]
fn a_rename_of_an_object_listed_twice_survives_a_reopen() {
    let objects = format!(
        "0\nDICTIONARY\n5\nFFF00\n330\n{{root}}\n100\nAcDbDictionary\n281\n1\n3\nFirst\n350\nFFF01\n3\nLast\n350\nFFF01\n{}",
        plot_settings("FFF01", "FFF00", "First", "DWG To PDF.pc3", "ISO_A3_(297.00_x_420.00_MM)", 688, ["", ""]),
    );
    let src = with_objects(&new_drawing_text(), &objects);
    let mut d = read(src.as_bytes(), "alias.dxf").unwrap();
    assert_eq!(d.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["First"], "the first key names it, as the save writes it");
    d.page_setups[0].name = "New".into();
    let text = String::from_utf8(write(&d, "alias.dxf").unwrap()).unwrap();
    let back = read(text.as_bytes(), "alias.dxf").unwrap();
    assert_eq!(back.page_setups.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["New"]);
}

#[test]
fn a_drawing_without_named_page_setups_writes_none() {
    let text = String::from_utf8(write(&Drawing::new_metric(), "plain.dxf").unwrap()).unwrap();
    assert!(records(&text).is_empty());
    assert!(!text.contains("ACAD_PLOTSETTINGS") && !text.contains("PLOTSETTINGS"));
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn named_page_setups_survive_a_dwg_save() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = read(source().as_bytes(), "source.dxf").unwrap();
    for edit in [false, true] {
        let mut d = d.clone();
        if edit {
            d.page_setups[0].page.scale = 0.02;
            d.page_setups.push(NamedPageSetup {
                name: "Made here".into(),
                model: false,
                page: PageSetup { device: "CADCraft PDF".into(), scale: 0.005, ..PageSetup::default() },
                file: None,
            });
        }
        let dwg = write(&d, "saved.dwg").unwrap();
        let back = read(&dwg, "saved.dwg").unwrap();
        assert_eq!(summary(&back), summary(&d), "edited: {edit}");
        let text = String::from_utf8(craft_dwg::dwg_to_dxf(&dwg).unwrap()).unwrap();
        let names: Vec<String> = records(&text).into_iter().map(|r| r.0).collect();
        let want: &[&str] = if edit { &["A3 for checking", "Model draft", "Made here"] } else { &["A3 for checking", "Model draft"] };
        assert_eq!(names, want, "edited: {edit}");
        assert_foreign_data_kept(&text, &format!("DWG, edited: {edit}"));
    }
}
