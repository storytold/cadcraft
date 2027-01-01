//! #1813: AutoCAD always writes an `AcDbVariableDictionary` in the named object dictionary;
//! ezdxf, and CADCraft's own DXF writer, do not. Vectric Aspire 10.5 reads an AC1018 DWG without
//! it as empty ("No data was imported..."), though it reads the same drawing as DXF (and as an
//! AC1032 DWG) fine. The DWG bridge adds the dictionary AutoCAD writes, with its usual variables,
//! when the DXF has none.

use std::io::Cursor;

use cadcraft_doc::{Common, Drawing, EntityKind, LwPolyline, Space};
use cadcraft_geom::{PolyVertex, Vec2};
use cadcraft_io::{SaveOptions, Version, write_with};

/// ezdxf's rectangle: one closed LWPOLYLINE in model space.
fn rectangle() -> Drawing {
    let mut d = Drawing::new_metric();
    let corners = [(0.0, 0.0), (4.0, 0.0), (4.0, 2.0), (0.0, 2.0)];
    let pl = LwPolyline {
        vertices: corners.iter().map(|(x, y)| PolyVertex::new(Vec2::new(*x, *y))).collect(),
        closed: true,
        const_width: 0.0,
        elevation: 0.0,
        plinegen: false,
    };
    d.add(&Space::Model, Common::default(), EntityKind::LwPolyline(pl)).expect("add the rectangle");
    d
}

/// The drawing variables in the named object dictionary, with their values, or nothing when the
/// dictionary is missing. Dictionary keys are case-insensitive in AutoCAD; its own spelling is
/// `AcDbVariableDictionary` (the DXF Reference calls it the ACDBVARIABLEDICTIONARY).
fn variable_dictionary(doc: &acadrust::CadDocument) -> Option<Vec<(String, String)>> {
    let acadrust::objects::ObjectType::Dictionary(root) = doc.objects.get(&doc.header.named_objects_dict_handle)? else {
        return None;
    };
    let acadrust::objects::ObjectType::Dictionary(vars) = doc.objects.get(&root.get("AcDbVariableDictionary")?)? else {
        return None;
    };
    Some(
        vars.entries
            .iter()
            .filter_map(|(name, handle)| match doc.objects.get(handle) {
                Some(acadrust::objects::ObjectType::DictionaryVariable(v)) => Some((name.clone(), v.value.clone())),
                _ => None,
            })
            .collect(),
    )
}

/// Read a DWG back with acadrust's reader, so the assertions inspect the file as another
/// application would rather than through CADCraft's own importer.
fn read_dwg(dwg: &[u8]) -> acadrust::CadDocument {
    acadrust::DwgReader::from_stream(Cursor::new(dwg)).read().expect("read the DWG back")
}

/// The value of the variable called `name`, matched case-insensitively as AutoCAD matches
/// dictionary keys, or nothing when the dictionary has no such entry.
fn value<'a>(vars: &'a [(String, String)], name: &str) -> Option<&'a str> {
    vars.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// #1813's regression: a DXF written without an `AcDbVariableDictionary` (as ezdxf and CADCraft
/// write them) must gain AutoCAD's dictionary when exported as an AC1018 DWG, so readers that
/// require it see the drawing's contents; the added objects must not break CADCraft's own read.
#[test]
fn an_ac1018_dwg_gets_the_variable_dictionary_autocad_always_writes() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = rectangle();
    let dxf = write_with(&d, "rect.dxf", &SaveOptions { version: Some(Version::R2000), binary: false }).expect("write the DXF");
    let text = String::from_utf8_lossy(&dxf).to_ascii_lowercase();
    assert!(!text.contains("acdbvariabledictionary"), "this DXF is one without the dictionary, like ezdxf's");

    let dwg = write_with(&d, "rect.dwg", &SaveOptions { version: Some(Version::R2004), binary: false }).expect("write the DWG");
    assert!(dwg.starts_with(b"AC1018"), "the DWG is AutoCAD 2004");
    let doc = read_dwg(&dwg);
    let vars = variable_dictionary(&doc).expect("AC1018 DWG: the named object dictionary has an AcDbVariableDictionary");

    // The variables AutoCAD keeps there, by name (Aspire needs at least the dictionary; these
    // are the ones the reference application writes).
    for (name, want) in [("CMLEADERSTYLE", "Standard"), ("CTABLESTYLE", "Standard"), ("CANNOSCALE", "1:1"), ("DIMASSOC", "2"), ("HIDETEXT", "1")] {
        assert_eq!(value(&vars, name), Some(want), "{name} in {vars:?}");
    }
    assert!(value(&vars, "LAYEREVAL").is_some() && value(&vars, "LAYERNOTIFY").is_some(), "{vars:?}");

    // The added objects don't disturb CADCraft's own read of the file: the rectangle is there.
    let back = cadcraft_io::read(&dwg, "rect.dwg").expect("CADCraft reads its own 2004 DWG");
    assert_eq!(back.model.len(), 1);
}

/// #3972: a drawing with a table style of its own keeps its variables on the way to a DWG, both
/// through a DXF CADCraft saved and from a DWG by way of one.
#[test]
fn a_current_table_style_keeps_the_other_variables_on_the_way_to_a_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = rectangle();
    d.table_styles.push(cadcraft_doc::TableStyle { name: "Doors".into(), ..Default::default() });
    d.mleader_styles.push(cadcraft_doc::MLeaderStyle { name: "Callout".into(), ..Default::default() });
    for (name, value) in [("CTABLESTYLE", "Doors"), ("CMLEADERSTYLE", "Callout"), ("CANNOSCALE", "1:2")] {
        d.header.set_str(name, value);
    }
    d.header.set_i64("DIMASSOC", 1);
    d.header.set_i64("HIDETEXT", 0);
    let dwg = |d: &Drawing| cadcraft_io::write(d, "t.dwg").expect("save DWG");
    let through_dxf = |d: &Drawing| cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).expect("reopen DXF");
    let variables = |doc: &acadrust::CadDocument| {
        let mut v = variable_dictionary(doc).expect("variable dictionary");
        v.sort();
        v
    };

    // Saved as DXF, reopened and saved as DWG, the drawing gets what a direct DWG save gets. A
    // direct save doesn't put CANNOSCALE, CMLEADERSTYLE or HIDETEXT of a new drawing in the
    // variable dictionary; CADCraft has its own record for the multileader style.
    let direct = dwg(&d);
    let by_dxf = dwg(&through_dxf(&d));
    assert_eq!(variables(&read_dwg(&by_dxf)), variables(&read_dwg(&direct)));
    let read = |b: &[u8]| {
        let d = cadcraft_io::read(b, "t.dwg").expect("open");
        ["CTABLESTYLE", "CMLEADERSTYLE", "CANNOSCALE", "DIMASSOC", "HIDETEXT"].map(|name| d.header.get(name).cloned())
    };
    // DIMASSOC too is compared with the direct save, not with the 1 set above: a DWG read back by
    // CADCraft gives 2 (#2978, open), because $DIMASSOC doesn't survive the conversion to DXF.
    // The file itself has the 1, in the dictionary.
    assert_eq!(read(&by_dxf), read(&direct));
    assert_eq!(value(&variables(&read_dwg(&by_dxf)), "DIMASSOC"), Some("1"));
    let reopened = cadcraft_io::read(&by_dxf, "t.dwg").expect("open");
    assert_eq!(reopened.header.str("CTABLESTYLE", ""), "Doors");
    assert_eq!(reopened.header.str("CMLEADERSTYLE", ""), "Callout");
    assert_eq!(reopened.header.str("CANNOSCALE", ""), "1:1");

    // A DWG with every variable changed, opened, saved as DXF, reopened and saved as DWG again.
    let mut source = read_dwg(&direct);
    let changed = [("CANNOSCALE", "1:2"), ("CMLEADERSTYLE", "Callout"), ("HIDETEXT", "0"), ("LAYEREVAL", "1"), ("LAYERNOTIFY", "1")];
    for (name, value) in changed {
        assert!(source.set_drawing_variable(name, value), "{name}");
    }
    let source = acadrust::DwgWriter::write_to_vec(&source).expect("write the source DWG");
    let opened = cadcraft_io::read(&source, "t.dwg").expect("open");
    let again = dwg(&through_dxf(&opened));
    assert_eq!(variables(&read_dwg(&again)), variables(&read_dwg(&source)));
}

#[test]
fn a_lone_table_style_dictionary_keeps_its_xdata_in_dwg() {
    use acadrust::{objects::ObjectType, xdata::XDataValue};

    cadcraft_io::dwg_worker::allow_in_process();
    // Synthetic DXF with xdata on each object separately and on both together.
    let dictionary_xdata = "1001\nTEST_APP\n1000\nDictionary data\n";
    let variable_xdata = "1001\nTEST_APP\n1000\nVariable data\n";
    for (dict_data, var_data) in [(dictionary_xdata, ""), ("", variable_xdata), (dictionary_xdata, variable_xdata)] {
        let source = format!(
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
             0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\n10\n330\n0\n100\nAcDbDictionary\n281\n1\n3\nAcDbVariableDictionary\n350\n12\n\
             0\nDICTIONARY\n5\n12\n330\n10\n100\nAcDbDictionary\n281\n1\n3\nCTABLESTYLE\n350\n13\n{dict_data}\
             0\nDICTIONARYVAR\n5\n13\n330\n12\n100\nDictionaryVariables\n280\n0\n1\nStandard\n{var_data}\
             0\nENDSEC\n0\nEOF\n"
        );
        let drawing = cadcraft_io::read_dxf(source.as_bytes()).expect("open the DXF");
        for version in [Version::R2004, Version::R2018] {
            let dwg = write_with(&drawing, "table.dwg", &SaveOptions { version: Some(version), binary: false }).expect("save the DWG");
            let doc = read_dwg(&dwg);
            let Some(ObjectType::Dictionary(root)) = doc.objects.get(&doc.header.named_objects_dict_handle) else {
                panic!("the DWG has a named object dictionary");
            };
            let dictionary = root.get("AcDbVariableDictionary").expect("the DWG has a variable dictionary");
            let Some(ObjectType::Dictionary(vars)) = doc.objects.get(&dictionary) else { panic!("the dictionary entry resolves") };
            let variable = vars.get("CTABLESTYLE").expect("the DWG keeps the table style variable");
            for (handle, input, payload) in [(dictionary, dict_data, "Dictionary data"), (variable, var_data, "Variable data")] {
                let expected = (!input.is_empty()).then(|| vec![XDataValue::String(payload.into())]);
                let saved = doc.object_xdata(handle).and_then(|d| d.get_record("TEST_APP")).map(|r| &r.values);
                assert_eq!(saved, expected.as_ref(), "{version:?}: {payload}");
            }
        }
    }
}

/// The dictionary must carry the drawing's own `$DIMASSOC` and `$HIDETEXT`, not AutoCAD's
/// defaults: a drawing that turned text hiding off or stores dimensions non-associatively keeps
/// those settings for every consumer that reads them from the dictionary.
#[test]
fn the_dictionary_keeps_the_drawings_dimassoc_and_hidetext() {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$DIMASSOC\n70\n1\n9\n$HIDETEXT\n70\n0\n0\nENDSEC\n0\nEOF\n";
    let dwg = craft_dwg::dxf_to_dwg_as(dxf.as_bytes(), "AC1018").expect("write the DWG");
    let doc = read_dwg(&dwg);
    let vars = variable_dictionary(&doc).expect("AC1018 DWG: the named object dictionary has an AcDbVariableDictionary");
    assert_eq!(value(&vars, "DIMASSOC"), Some("1"), "DIMASSOC in {vars:?}");
    assert_eq!(value(&vars, "HIDETEXT"), Some("0"), "HIDETEXT in {vars:?}");
    // The DWG's own header settings match the dictionary, so both kinds of consumer agree.
    assert_eq!(doc.header.dimension_associativity, 1);
    assert_eq!(doc.header.hide_text, 0);
}

/// A header variable holding a value the variable doesn't accept is written with AutoCAD's
/// default, as a hostile file can put any integer there.
#[test]
fn impossible_header_values_fall_back_to_the_defaults() {
    let dxf = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$DIMASSOC\n70\n9\n9\n$HIDETEXT\n70\n7\n0\nENDSEC\n0\nEOF\n";
    let dwg = craft_dwg::dxf_to_dwg_as(dxf.as_bytes(), "AC1018").expect("write the DWG");
    let doc = read_dwg(&dwg);
    let vars = variable_dictionary(&doc).expect("AC1018 DWG: the named object dictionary has an AcDbVariableDictionary");
    assert_eq!(value(&vars, "DIMASSOC"), Some("2"), "DIMASSOC in {vars:?}");
    assert_eq!(value(&vars, "HIDETEXT"), Some("1"), "HIDETEXT in {vars:?}");
}

/// AC1032 (AutoCAD 2018) DWGs get the dictionary too: ZWCAD 2025's AUDIT reports a 2018 DWG
/// without it as an error (#2885, storytold/craft-libs#4971).
#[test]
fn an_ac1032_dwg_gets_the_variable_dictionary_too() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = rectangle();
    let dwg = write_with(&d, "rect.dwg", &SaveOptions { version: Some(Version::R2018), binary: false }).expect("write the DWG");
    assert!(dwg.starts_with(b"AC1032"));
    let doc = read_dwg(&dwg);
    let vars = variable_dictionary(&doc).expect("AC1032 DWG: the named object dictionary has an AcDbVariableDictionary");
    assert_eq!(value(&vars, "DIMASSOC"), Some("2"), "DIMASSOC in {vars:?}");
    assert_eq!(value(&vars, "HIDETEXT"), Some("1"), "HIDETEXT in {vars:?}");
}

/// A drawing that already has the dictionary must keep its own entries and values: conversion
/// only supplies AutoCAD's dictionary when it is absent, rather than merging defaults into one
/// that a producer such as ezdxf's `add_dict_var` already wrote.
#[test]
fn a_variable_dictionary_the_drawing_has_is_left_alone() {
    // A drawing that already has the dictionary keeps its own values and entries (here only
    // CMLEADERSTYLE, as ezdxf's add_dict_var("CMLEADERSTYLE", "Standard") writes it): a DWG
    // export must not add defaults next to them.
    let mut source = acadrust::CadDocument::new();
    source.version = acadrust::DxfVersion::AC1015;
    assert!(source.set_drawing_variable("CMLEADERSTYLE", "Notes"));
    let dxf = acadrust::DxfWriter::new(&source).write_to_vec().expect("write a DXF with the dictionary");

    let dwg = craft_dwg::dxf_to_dwg_as(&dxf, "AC1018").expect("write the DWG");
    let doc = read_dwg(&dwg);
    let vars = variable_dictionary(&doc).expect("the drawing's dictionary is kept");
    assert_eq!(vars.len(), 1, "{vars:?}");
    assert_eq!(value(&vars, "CMLEADERSTYLE"), Some("Notes"), "{vars:?}");
}
