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

/// The colours of the fixture's line, of its line in the block and of its layer, where `d` has them.
fn colours(d: &Drawing) -> Vec<Color> {
    let block = d.blocks.get("TAG").into_iter().flat_map(|b| b.entities.iter());
    d.model.iter().chain(block).map(|e| e.common.color).chain(d.layer("PAINT").map(|l| l.color)).collect()
}

#[test]
fn a_dwg_2000_save_leaves_colour_book_names_out_and_says_so() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = read(DXF.as_bytes(), "a.dxf").unwrap();
    assert_eq!(book_names(&d), 3, "the fixture's names were read");
    for version in [Version::R2000, Version::R2004] {
        let dwg = write_with(&d, "a.dwg", &SaveOptions { version: Some(version), binary: false }).unwrap();
        let back = read(&dwg, "a.dwg").unwrap();
        let notes = dwg_notes(&d, version);
        let noted = notes.iter().any(|n| n.contains("colour book") && n.contains("2 objects") && n.contains("1 layer"));
        if version == Version::R2000 {
            assert_eq!(book_names(&back), 0);
            assert!(noted, "{notes:?}");
        } else {
            assert_eq!(book_names(&back), 3);
            assert!(!notes.iter().any(|n| n.contains("colour book")), "{notes:?}");
        }
        // The line, the line in the block and the layer are all there, each with a colour of its own.
        let kept = colours(&back);
        assert_eq!(kept.len(), 3, "{version:?}: {kept:?}");
        assert!(kept.iter().all(|c| matches!(c, Color::Index(_) | Color::True(_))), "{version:?}: {kept:?}");
        if version >= Version::R2004 {
            assert_eq!(kept, colours(&d), "{version:?}");
        }
    }
    assert_eq!(book_names(&d), 3, "the open drawing is unchanged");
}
