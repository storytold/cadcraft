//! The parameters of an associative array (`AcDbAssocActionParam`) start with a marker that is 1
//! in a DWG since 2013 and 0 before (#4786).

use std::io::Cursor;

use acadrust::objects::{AssociativeData, ObjectType};
use cadcraft_doc::Drawing;
use cadcraft_io::{SaveOptions, Version, read, write_with};

/// A drawing of `acadver` whose named object dictionary holds an array's vertex parameter, whose
/// `AcDbAssocActionParam` holds `groups`.
fn drawing(acadver: &str, groups: &str) -> Drawing {
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\n{acadver}\n0\nENDSEC\n\
0\nSECTION\n2\nCLASSES\n0\nCLASS\n1\nACDBASSOCVERTEXACTIONPARAM\n2\nAcDbAssocVertexActionParam\n3\nObjectDBX Classes\n90\n1025\n280\n0\n281\n0\n0\nENDSEC\n\
0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n3\nTESTPARAM\n350\n20\n\
0\nACDBASSOCVERTEXACTIONPARAM\n5\n20\n330\nC\n100\nAcDbAssocActionParam\n{groups}100\nAcDbAssocSingleDependencyActionParam\n90\n0\n330\n0\n\
100\nAcDbAssocVertexActionParam\n90\n0\n10\n0.0\n20\n0.0\n30\n1.0\n0\nENDSEC\n0\nEOF\n"
    );
    read(dxf.as_bytes(), "a.dxf").unwrap()
}

fn save(d: &Drawing, version: Version) -> Vec<u8> {
    cadcraft_io::dwg_worker::allow_in_process();
    write_with(d, "a.dwg", &SaveOptions { version: Some(version), binary: false }).unwrap()
}

/// The marker, version and name of the parameter in a DWG.
fn param(dwg: &[u8]) -> (i16, i32, String) {
    let doc = acadrust::DwgReader::from_stream(Cursor::new(dwg)).read().unwrap();
    let found = doc.objects.values().find_map(|o| match o {
        ObjectType::Associative(a) => match &a.data {
            AssociativeData::VertexActionParam(p) => Some(p.single_dependency.action_param.clone()),
            _ => None,
        },
        _ => None,
    });
    let p = found.expect("the parameter is written");
    (p.is_r2013, p.version, p.name)
}

#[test]
fn an_array_parameter_has_the_marker_of_the_dwg_it_is_saved_in() {
    let (older, later) = (drawing("AC1024", "90\n0\n1\nBaseNormal\n"), drawing("AC1032", "90\n1\n90\n0\n1\nBaseNormal\n"));
    for (version, marker) in [(Version::R2010, 0), (Version::R2013, 1), (Version::R2018, 1)] {
        for d in [&older, &later] {
            assert_eq!(param(&save(d, version)), (marker, 0, "BaseNormal".into()), "{version:?}");
        }
    }
}

#[test]
fn an_array_parameter_follows_the_version_from_one_dwg_to_the_next() {
    let mut d = drawing("AC1024", "90\n0\n1\nBaseNormal\n");
    for (version, marker) in [(Version::R2010, 0), (Version::R2018, 1), (Version::R2010, 0)] {
        let dwg = save(&d, version);
        assert_eq!(param(&dwg), (marker, 0, "BaseNormal".into()), "{version:?}");
        d = read(&dwg, "a.dwg").unwrap();
    }
}

/// Only a parameter in the layout of a file before 2013 gets another marker.
#[test]
fn an_array_parameter_in_an_unknown_layout_is_left_as_it_is() {
    for groups in ["90\n2\n1\nBaseNormal\n", "90\n0\n70\n5\n1\nBaseNormal\n"] {
        let marker = param(&save(&drawing("AC1024", groups), Version::R2018)).0;
        assert_eq!(marker.to_string(), groups.lines().nth(1).unwrap());
    }
}

#[test]
fn an_xrecord_keeps_application_data_that_looks_like_a_parameter() {
    // Synthetic dictionary and application data for this test.
    let dxf = b"0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n281\n1\n3\nTEST\n350\n20\n\
0\nXRECORD\n5\n20\n330\nC\n100\nAcDbXrecord\n280\n1\n100\nAcDbAssocActionParam\n90\n0\n1\nname\n0\nENDSEC\n0\nEOF\n";
    let drawing = read(dxf, "a.dxf").unwrap();
    let saved = read(&save(&drawing, Version::R2018), "a.dwg").unwrap();
    let record = saved.foreign.objects.iter().find(|o| o.kind == "XRECORD" && o.tags.iter().any(|t| t.code == 1 && t.value == "name")).unwrap();
    assert_eq!(record.tags.iter().find(|t| t.code == 90).unwrap().value, "0");
}
