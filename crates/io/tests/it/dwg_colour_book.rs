//! A colour book colour (DXF group 430) has a place in a DWG from 2004. A DWG 2000 save leaves the
//! names out, says so, and keeps the colours; it used to fail altogether on an object with one.

use cadcraft_color::Color;
use cadcraft_doc::Drawing;
use cadcraft_io::{SaveOptions, Version, dwg_notes, read, write_with};

/// A layer, a line and a line in a block, each with a book colour.
const DXF: &str = "\
0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1018\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n70\n1\n\
0\nLAYER\n5\n101\n100\nAcDbSymbolTableRecord\n100\nAcDbLayerTableRecord\n2\nPAINT\n70\n0\n62\n5\n420\n2652360\n430\nMY BOOK$Layer blue\n6\nContinuous\n\
0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n\
0\nBLOCK\n5\n102\n8\n0\n100\nAcDbEntity\n100\nAcDbBlockBegin\n2\nTAG\n70\n2\n10\n0\n20\n0\n30\n0\n3\nTAG\n\
0\nLINE\n5\n103\n100\nAcDbEntity\n8\n0\n62\n5\n420\n2652360\n430\nMY BOOK$Inner blue\n100\nAcDbLine\n10\n0\n20\n0\n30\n0\n11\n1\n21\n1\n31\n0\n\
0\nENDBLK\n5\n104\n8\n0\n100\nAcDbEntity\n100\nAcDbBlockEnd\n\
0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n\
0\nLINE\n5\n105\n100\nAcDbEntity\n8\nPAINT\n62\n5\n420\n2652360\n430\nMY BOOK$Line blue\n100\nAcDbLine\n10\n0\n20\n0\n30\n0\n11\n10\n21\n10\n31\n0\n\
0\nENDSEC\n0\nEOF\n";

/// The colour book names `d` still has, as a DXF of it spells them.
fn book_names(d: &Drawing) -> usize {
    let dxf = write_with(d, "a.dxf", &SaveOptions { version: Some(Version::R2018), binary: false }).unwrap();
    String::from_utf8_lossy(&dxf).matches("MY BOOK").count()
}

/// The colours of the entities in model space, of those in the block and of the layer, each where
/// `d` has it: the fixture has one line, one line in the block and the layer.
fn colours(d: &Drawing) -> (Vec<Color>, Vec<Color>, Option<Color>) {
    let of = |entities: &cadcraft_doc::EntityStore| entities.iter().map(|e| e.common.color).collect::<Vec<_>>();
    (of(&d.model), d.blocks.get("TAG").map(|b| of(&b.entities)).unwrap_or_default(), d.layer("PAINT").map(|l| l.color))
}

/// `d` saved as a DWG of `version` and read again.
fn through_dwg(d: &Drawing, version: Version) -> Drawing {
    let dwg = write_with(d, "a.dwg", &SaveOptions { version: Some(version), binary: false }).unwrap();
    read(&dwg, "a.dwg").unwrap()
}

#[test]
fn a_dwg_2000_save_leaves_colour_book_names_out_and_says_so() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = read(DXF.as_bytes(), "a.dxf").unwrap();
    assert_eq!(book_names(&d), 3, "the fixture's names were read");
    // The same drawing without the three names (each 430 group and its value taken out).
    let plain: String =
        DXF.split("430\n").enumerate().map(|(i, part)| if i == 0 { part } else { part.split_once('\n').map_or("", |(_, rest)| rest) }).collect();
    let plain = read(plain.as_bytes(), "a.dxf").unwrap();
    assert_eq!((book_names(&plain), colours(&plain)), (0, colours(&d)), "only the names differ");
    for version in [Version::R2000, Version::R2004] {
        let back = through_dwg(&d, version);
        let notes = dwg_notes(&d, version);
        let noted = notes.iter().any(|n| n.contains("colour book") && n.contains("2 objects") && n.contains("1 layer"));
        // The line, the line in the block and the layer are each there.
        let (line, in_block, layer) = colours(&back);
        assert!(line.len() == 1 && in_block.len() == 1 && layer.is_some(), "{version:?}: {line:?}, {in_block:?}, {layer:?}");
        if version == Version::R2000 {
            assert_eq!(book_names(&back), 0);
            assert!(noted, "{notes:?}");
            // Only the names are gone: the colours are those the drawing without names comes back with.
            assert_eq!(colours(&back), colours(&through_dwg(&plain, version)));
            assert!(line.iter().chain(&in_block).chain(&layer).all(|c| matches!(c, Color::Index(_) | Color::True(_))), "{:?}", colours(&back));
        } else {
            assert_eq!(book_names(&back), 3);
            assert!(!notes.iter().any(|n| n.contains("colour book")), "{notes:?}");
            assert_eq!(colours(&back), colours(&d));
        }
    }
    assert_eq!(book_names(&d), 3, "the open drawing is unchanged");
}

/// An entity kept as read can have its colour book name after its own marker. The DWG writer takes
/// it for the entity's name there too, so a DWG 2000 save leaves that one out as well and counts it.
#[test]
fn a_dwg_2000_save_leaves_out_a_name_after_the_entitys_own_marker() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mesh = "0\nMESH\n5\n106\n100\nAcDbEntity\n8\n0\n100\nAcDbSubDMesh\n71\n2\n72\n0\n91\n0\n92\n0\n93\n0\n94\n0\n95\n0\n62\n5\n420\n2652360\n430\nMY BOOK$Mesh blue\n";
    let d = read(DXF.replace("0\nENDSEC\n0\nEOF\n", &format!("{mesh}0\nENDSEC\n0\nEOF\n")).as_bytes(), "a.dxf").unwrap();
    assert_eq!(book_names(&d), 4, "the mesh keeps its name with the others");
    let options = SaveOptions { version: Some(Version::R2000), binary: false };
    write_with(&d, "a.dwg", &options).expect("the save is not refused");
    let notes = dwg_notes(&d, Version::R2000);
    assert!(notes.iter().any(|n| n.contains("colour book") && n.contains("3 objects") && n.contains("1 layer")), "{notes:?}");
}

/// Two xrefs whose names differ only in case have one set of layers in the drawing; a DWG cannot
/// tell their names apart, so one is saved under a new name with layers of its own. The note counts
/// the layers of the file: as many as a DWG 2004, which has a place for the names, keeps them for.
#[test]
fn the_note_counts_the_layers_of_an_xref_saved_under_a_new_name() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = read(DXF.replace("PAINT", "SITE|PAINT").as_bytes(), "a.dxf").unwrap();
    for (name, path) in [("SITE", "a/site.dwg"), ("site", "b/site.dwg")] {
        let xref = cadcraft_doc::Block { xref_path: Some(path.into()), ..cadcraft_doc::Block::new(name) };
        d.blocks.insert(name.into(), std::sync::Arc::new(xref));
    }
    let with_a_name = |d: &Drawing| {
        let dxf = write_with(d, "a.dxf", &SaveOptions { version: Some(Version::R2018), binary: false }).unwrap();
        String::from_utf8_lossy(&dxf).matches("MY BOOK$Layer blue").count()
    };
    let in_the_file = with_a_name(&through_dwg(&d, Version::R2004));
    assert!(in_the_file > with_a_name(&d), "the file has the layer once for each xref");
    let notes = dwg_notes(&d, Version::R2000);
    assert!(notes.iter().any(|n| n.contains("colour book") && n.contains(&format!("{in_the_file} layers"))), "{in_the_file} layers: {notes:?}");
}
