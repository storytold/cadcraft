//! A drawing whose entities CADCraft models all keeps what other programs attached to them. A save
//! places no unmodelled entity then, which it does in a step of its own (#1077).
use cadcraft_doc::EntityKind;
use cadcraft_io::{read_dxf, write};
use craft_dxf::Tag;

/// A line with xdata and an extension dictionary, whose record holds `note`.
fn line(handle: &str, note: &str) -> String {
    format!(
        "0\nLINE\n5\n{handle}\n102\n{{ACAD_XDICTIONARY\n360\n{handle}1\n102\n}}\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n\
         10\n0\n20\n0\n11\n5\n21\n0\n1001\nACME\n1000\n{note}\n"
    )
}

fn attached(handle: &str, note: &str) -> String {
    format!(
        "0\nDICTIONARY\n5\n{handle}1\n330\n{handle}\n100\nAcDbDictionary\n280\n1\n3\nACME_NOTE\n360\n{handle}2\n\
         0\nXRECORD\n5\n{handle}2\n330\n{handle}1\n100\nAcDbXrecord\n280\n1\n1\n{note}\n"
    )
}

fn source() -> String {
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nAPPID\n5\n9\n70\n1\n0\nAPPID\n5\n10\n2\nACME\n70\n0\n0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n5\n20\n8\n0\n2\nPART\n70\n0\n10\n0\n20\n0\n30\n0\n{}0\nENDBLK\n5\n21\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n{}0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n{}{}0\nENDSEC\n0\nEOF\n",
        line("A1", "in the block"),
        line("B1", "in the model"),
        attached("A1", "in the block"),
        attached("B1", "in the model"),
    )
}

#[test]
fn data_attached_to_lines_stays_with_each_line() {
    let d = read_dxf(source().as_bytes()).unwrap();
    let unknown = |e: &std::sync::Arc<cadcraft_doc::Entity>| matches!(e.kind, EntityKind::Unknown(_));
    assert!(!d.model.iter().chain(d.blocks.values().flat_map(|b| b.entities.iter())).any(unknown), "every entity is modelled");
    let tags = craft_dxf::parse(&write(&d, "lines.dxf").unwrap()).unwrap();
    let sections = craft_dxf::sections(&tags);
    let records = |name: &str| craft_dxf::records(&sections.iter().find(|s| s.name == name).unwrap().tags);
    let objects = records("OBJECTS");
    let value = |t: &[Tag], code: i32| t.iter().find(|t| t.code == code).map(Tag::str);
    let object =
        |h: Option<String>| objects.iter().find(|(_, t)| h.is_some() && value(t, 5) == h).map(|(_, t)| t.to_vec()).expect("the object is written");
    for (section, note) in [("BLOCKS", "in the block"), ("ENTITIES", "in the model")] {
        let lines: Vec<Vec<Tag>> = records(section).iter().filter(|(k, _)| k == "LINE").map(|(_, t)| t.to_vec()).collect();
        assert_eq!(lines.len(), 1, "{section}");
        assert_eq!(value(&lines[0], 1000).as_deref(), Some(note), "{section}: xdata");
        let dictionary = object(value(&lines[0], 360));
        assert_eq!(value(&object(value(&dictionary, 360)), 1).as_deref(), Some(note), "{section}: extension dictionary");
    }
}
