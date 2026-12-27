//! Original synthetic geometry, style values and xdata, licensed with the repository.
//! The fixed fields follow Autodesk's 2010 DXF Reference, VISUALSTYLE, pp. 208-210:
//! https://images.autodesk.com/adsk/files/acad_dxf1.pdf

use cadcraft_doc::{Common, Drawing, EntityKind, Handle, Space, Viewport};
use cadcraft_io::{SaveOptions, Version};

fn source(version: &str) -> String {
    let mut text = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\n{version}\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nAPPID\n5\n10\n100\nAcDbSymbolTable\n70\n1\n\
         0\nAPPID\n5\n11\n330\n10\n100\nAcDbSymbolTableRecord\n100\nAcDbRegAppTableRecord\n2\nACAD\n70\n0\n0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n30\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n0\n20\n0\n30\n0\n11\n10\n21\n5\n31\n0\n0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n3\nACAD_VISUALSTYLE\n350\n20\n\
         0\nDICTIONARY\n5\n20\n330\nC\n100\nAcDbDictionary\n281\n1\n3\nSynthetic0\n350\n21\n3\nSynthetic1\n350\n22\n"
    );
    for index in 0..2 {
        text.push_str(&format!(
            "0\nVISUALSTYLE\n5\n{:X}\n330\n20\n100\nAcDbVisualStyle\n2\nSynthetic{index}\n\
             70\n0\n71\n1\n72\n1\n73\n1\n90\n0\n40\n1.0\n41\n0.5\n63\n7\n\
             74\n2\n91\n0\n64\n7\n65\n7\n75\n1\n175\n1\n42\n30.0\n92\n0\n66\n7\n43\n1.0\n\
             76\n1\n77\n0\n78\n0\n67\n7\n79\n1\n170\n0\n171\n0\n290\n0\n174\n0\n93\n0\n44\n0.0\n173\n0\n291\n0\n\
             1001\nACAD\n1000\nAcRTDxfName\n1000\nVISUALSTYLE\n",
            0x21 + index
        ));
    }
    text.push_str("0\nENDSEC\n0\nEOF\n");
    text
}

#[test]
fn legacy_visualstyles_are_left_out_of_2007_dwg_and_2013_dxf_only() {
    cadcraft_io::dwg_worker::allow_in_process();
    for from in ["AC1021", "AC1024"] {
        let drawing = cadcraft_io::read_dxf(source(from).as_bytes()).unwrap();
        let styles = || drawing.foreign.objects.iter().filter(|object| object.kind == "VISUALSTYLE").count();
        assert_eq!(styles(), 2);
        for version in [Version::R2007, Version::R2013] {
            let options = SaveOptions { version: Some(version), binary: false };
            let (bytes, report) = cadcraft_io::write_noted(&drawing, "styles.dwg", &options).unwrap();
            let back = cadcraft_io::read(&bytes, "styles.dwg").unwrap();
            assert!(back.model.iter().any(|entity| matches!(entity.kind, EntityKind::Line(_))));
            let retained = back
                .foreign
                .objects
                .iter()
                .any(|object| object.kind == "VISUALSTYLE" && object.tags.iter().any(|tag| tag.code == 2 && tag.value.starts_with("Synthetic")));
            if version == Version::R2007 {
                // The pinned encoder omits the fixed-layout styles and counts them;
                // the compat count for hosts agrees.
                assert_eq!(report.get("VISUALSTYLE"), Some(&2), "R2007 omissions reported");
                assert_eq!(cadcraft_io::dwg_compat_lost(&drawing, version).get("VISUALSTYLE"), Some(&2));
                assert!(!retained, "fixed-layout styles are left out of an R2007 DWG");
            } else {
                assert!(!report.contains_key("VISUALSTYLE"));
                assert!(retained);
            }
            let (dxf, report) = cadcraft_io::write_noted(&drawing, "styles.dxf", &options).unwrap();
            assert!(report.is_empty());
            let back = cadcraft_io::read_dxf(&dxf).unwrap();
            let kept = back.foreign.objects.iter().filter(|object| object.kind == "VISUALSTYLE").count();
            assert_eq!(kept, if version == Version::R2013 { 0 } else { 2 }, "{version:?}");
        }
        assert_eq!(styles(), 2);
    }
}

#[test]
fn orphaned_legacy_visualstyles_are_not_reported_as_compatibility_omissions() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut drawing = cadcraft_io::read_dxf(source("AC1021").as_bytes()).unwrap();
    let foreign = std::sync::Arc::make_mut(&mut drawing.foreign);
    let orphan = foreign.objects.iter_mut().find(|object| object.kind == "VISUALSTYLE").unwrap();
    orphan.tags.iter_mut().find(|tag| tag.code == 330).unwrap().value = "FF".into();
    let options = SaveOptions { version: Some(Version::R2007), binary: false };
    let (bytes, report) = cadcraft_io::write_noted(&drawing, "styles.dwg", &options).unwrap();
    let back = cadcraft_io::read(&bytes, "styles.dwg").unwrap();
    assert!(back.model.iter().any(|entity| matches!(entity.kind, EntityKind::Line(_))));
    // Only the still-owned style is in the saved view: it is omitted and counted
    // (1). The orphan is not counted by either path.
    assert_eq!(cadcraft_io::dwg_compat_lost(&drawing, Version::R2007).get("VISUALSTYLE"), Some(&1));
    assert_eq!(report.get("VISUALSTYLE"), Some(&1));
    // Nor by a DXF: no version keeps it, so 2010 is no way to save it.
    assert_eq!(cadcraft_io::dxf_compat_lost(&drawing, Version::R2018).get("VISUALSTYLE"), Some(&1));
}

#[test]
fn newer_visualstyle_properties_are_kept_in_2007_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let document = acadrust::DxfReader::from_reader(std::io::Cursor::new(source("AC1027").into_bytes())).unwrap().read().unwrap();
    let modern = acadrust::DxfWriter::new(&document).write_to_vec().unwrap();
    let drawing = cadcraft_io::read_dxf(&modern).unwrap();
    assert!(drawing.foreign.objects.iter().any(|object| object.kind == "VISUALSTYLE" && object.tags.iter().any(|tag| tag.code == 176)));
    let options = SaveOptions { version: Some(Version::R2007), binary: false };
    let (bytes, report) = cadcraft_io::write_noted(&drawing, "styles.dwg", &options).unwrap();
    assert!(!report.contains_key("VISUALSTYLE"));
    let back = cadcraft_io::read(&bytes, "styles.dwg").unwrap();
    assert!(
        back.foreign
            .objects
            .iter()
            .any(|object| { object.kind == "VISUALSTYLE" && object.tags.iter().any(|tag| tag.code == 2 && tag.value.starts_with("Synthetic")) })
    );
}

type Groups = Vec<(String, String)>;

fn groups(list: &[(&str, &str)]) -> Groups {
    list.iter().map(|(code, value)| (code.to_string(), value.to_string())).collect()
}

fn pairs(text: &str) -> Groups {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    lines.as_chunks::<2>().0.iter().map(|[code, value]| (code.to_string(), value.to_string())).collect()
}

fn saved(drawing: &Drawing, version: Version) -> Groups {
    let options = SaveOptions { version: Some(version), binary: false };
    pairs(&String::from_utf8(cadcraft_io::write_with(drawing, "styles.dxf", &options).unwrap()).unwrap())
}

/// The groups of every `kind` record, without its type.
fn records<'a>(file: &'a [(String, String)], kind: &str) -> Vec<&'a [(String, String)]> {
    let starts = (0..file.len()).filter(|&i| file[i].0 == "0" && file[i].1 == kind);
    starts.map(|i| file[i + 1..].split(|group| group.0 == "0").next().unwrap()).collect()
}

fn value<'a>(record: &'a [(String, String)], code: &str) -> Option<&'a str> {
    record.iter().find(|group| group.0 == code).map(|group| group.1.as_str())
}

/// A drawing read from a `from` file with one visual style of these `properties`, which has an extension dictionary and is
/// named by the ACAD_VISUALSTYLE dictionary, an XRECORD and the layout viewport returned.
fn styled(from: Version, properties: &[(&str, &str)]) -> (Drawing, Handle) {
    let mut drawing = Drawing::default();
    let paper = Space::Paper(drawing.layouts[0].name.clone());
    let viewport = Viewport { width: 80.0, height: 60.0, view_height: 50.0, id: 2, ..Viewport::default() };
    let viewport = drawing.add(&paper, Common::default(), EntityKind::Viewport(viewport)).unwrap();
    let mut file = saved(&drawing, from);

    let at = file.iter().position(|group| group.0 == "5" && group.1 == viewport.hex()).unwrap();
    let flags = at + file[at..].iter().position(|group| group.0 == "90").unwrap() + 1;
    file.splice(flags..flags, groups(&[("348", "AAA1")]));

    let objects = file.iter().position(|group| group.0 == "2" && group.1 == "OBJECTS").unwrap();
    let root = file[objects + 2].1.clone();
    let root = root.as_str();
    let end = objects + file[objects..].iter().position(|group| group.1 == "ENDSEC").unwrap();
    let mut added = groups(&[("0", "DICTIONARY"), ("5", "AAA0"), ("330", root), ("100", "AcDbDictionary"), ("281", "1")]);
    added.extend(groups(&[("3", "Synthetic"), ("350", "AAA1"), ("0", "VISUALSTYLE"), ("5", "AAA1")]));
    added.extend(groups(&[("102", "{ACAD_XDICTIONARY"), ("360", "AAA2"), ("102", "}"), ("330", "AAA0")]));
    added.extend(groups(&[("100", "AcDbVisualStyle"), ("2", "Synthetic")]));
    added.extend(groups(properties));
    added.extend(groups(&[("0", "DICTIONARY"), ("5", "AAA2"), ("330", "AAA1"), ("100", "AcDbDictionary"), ("281", "1")]));
    added.extend(groups(&[("3", "OWNED"), ("350", "AAA3")]));
    added.extend(groups(&[("0", "XRECORD"), ("5", "AAA3"), ("330", "AAA2"), ("100", "AcDbXrecord"), ("280", "1"), ("1", "owned")]));
    added.extend(groups(&[("0", "XRECORD"), ("5", "AAA4"), ("330", root), ("100", "AcDbXrecord"), ("280", "1"), ("1", "uses"), ("340", "AAA1")]));
    file.splice(end..end, added);
    let entries = objects + file[objects..].iter().position(|group| group.0 == "281").unwrap() + 1;
    file.splice(entries..entries, groups(&[("3", "ACAD_VISUALSTYLE"), ("350", "AAA0"), ("3", "USES_STYLE"), ("350", "AAA4")]));

    let text: String = file.iter().map(|(code, value)| format!("{code}\n{value}\n")).collect();
    (cadcraft_io::read_dxf(text.as_bytes()).unwrap(), viewport)
}

/// What names the style: the XRECORD's 340 and the viewport's 348.
fn references(file: &[(String, String)], viewport: Handle) -> [Option<&str>; 2] {
    let uses = records(file, "XRECORD").into_iter().find(|record| value(record, "1") == Some("uses")).unwrap();
    let viewport = records(file, "VIEWPORT").into_iter().find(|record| value(record, "5") == Some(viewport.hex().as_str())).unwrap();
    [value(uses, "340"), value(viewport, "348")]
}

fn assert_kept(drawing: &Drawing, viewport: Handle, version: Version) {
    let file = saved(drawing, version);
    let styles = records(&file, "VISUALSTYLE");
    assert_eq!(styles.len(), 1, "{version:?}");
    let style = value(styles[0], "5");
    assert_eq!(references(&file, viewport), [style, style], "{version:?}");
    assert!(file.iter().any(|group| group.0 == "3" && group.1 == "Synthetic"), "{version:?}");
}

/// Made-up values for the older layout, without group 177 and with 2 there.
const OLDER: [&[(&str, &str)]; 2] = [
    &[("70", "0"), ("71", "1"), ("72", "1"), ("73", "1"), ("90", "0"), ("40", "1.0"), ("41", "0.5"), ("291", "0")],
    &[("70", "0"), ("177", "2"), ("291", "0"), ("71", "1"), ("176", "1"), ("72", "1"), ("176", "1"), ("41", "0.5"), ("176", "1")],
];

/// A visual style in the older layout from a file before 2013 stays out of a DXF 2013 or later,
/// with what it owns and every reference to it (#4785).
#[test]
fn old_layout_visualstyles_leave_nothing_in_a_dxf_from_2013() {
    for properties in OLDER {
        let (drawing, viewport) = styled(Version::R2010, properties);
        for version in [Version::R2007, Version::R2010] {
            assert_kept(&drawing, viewport, version);
        }
        for version in [Version::R2013, Version::R2018] {
            let file = saved(&drawing, version);
            assert!(records(&file, "VISUALSTYLE").is_empty(), "{version:?}");
            assert!(!file.iter().any(|group| group.0 == "3" && matches!(group.1.as_str(), "Synthetic" | "OWNED")), "{version:?}");
            assert_eq!(references(&file, viewport), [Some("0"), Some("0")], "{version:?}");
        }
        // The save counts the style and what it owns: the dictionary and its XRECORD.
        let lost = cadcraft_io::dxf_compat_lost(&drawing, Version::R2018);
        assert_eq!(["VISUALSTYLE", "DICTIONARY", "XRECORD"].map(|kind| lost.get(kind)), [Some(&1); 3], "{lost:?}");
        // The drawing still has it, so AutoLISP does too.
        assert!(cadcraft_io::object_records(&drawing).iter().any(|(kind, _, _)| kind == "VISUALSTYLE"));
    }
}

/// Another program can write the older layout in a 2013 or later file, as the DXF Reference has it:
/// a save doesn't take such a style out of the file it came in.
#[test]
fn old_layout_visualstyles_read_from_a_dxf_from_2013_are_kept() {
    for properties in OLDER {
        for from in [Version::R2013, Version::R2018] {
            let (drawing, viewport) = styled(from, properties);
            for version in [Version::R2010, Version::R2013, Version::R2018] {
                assert_kept(&drawing, viewport, version);
            }
            assert!(cadcraft_io::dxf_compat_lost(&drawing, Version::R2018).is_empty());
        }
    }
}

#[test]
fn new_layout_visualstyles_are_kept_in_a_dxf_from_2013() {
    let properties = [("70", "0"), ("177", "3"), ("291", "0"), ("70", "2"), ("90", "1"), ("176", "1"), ("40", "0.5"), ("176", "1")];
    let (drawing, viewport) = styled(Version::R2010, &properties);
    for version in [Version::R2013, Version::R2018] {
        assert_kept(&drawing, viewport, version);
    }
    assert!(cadcraft_io::dxf_compat_lost(&drawing, Version::R2018).is_empty());
}

/// A DWG's styles are in the layout of the DWG's version, so an older one's stay out as well.
#[test]
fn old_layout_visualstyles_of_an_older_dwg_are_left_out_of_a_dxf_from_2013() {
    cadcraft_io::dwg_worker::allow_in_process();
    let drawing = cadcraft_io::read_dxf(source("AC1018").as_bytes()).unwrap();
    let options = SaveOptions { version: Some(Version::R2004), binary: false };
    let dwg = cadcraft_io::write_with(&drawing, "styles.dwg", &options).unwrap();
    let back = cadcraft_io::read(&dwg, "styles.dwg").unwrap();
    assert_eq!(records(&saved(&back, Version::R2010), "VISUALSTYLE").len(), 2);
    assert!(records(&saved(&back, Version::R2018), "VISUALSTYLE").is_empty());
}
