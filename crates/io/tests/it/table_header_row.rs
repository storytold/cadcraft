//! The title, header and data rows of a table another program made (#3694).

#![cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]

use acadrust::entities::{EntityType, table::Table as ForeignTable};
use cadcraft_doc::{Common, Drawing, EntityKind, Space, Table, TableCell, TableStyle};

fn table_of(d: &Drawing) -> Table {
    d.model.iter().find_map(|e| if let EntityKind::Table(t) = &e.kind { Some(t.clone()) } else { None }).unwrap()
}

/// A four-row table with a merged first row, as another program would leave it: without CADCraft's
/// data, in a DWG of the version `version`, after `edit`.
fn foreign(version: acadrust::DxfVersion, header_on: bool, edit: impl FnOnce(&mut ForeignTable)) -> Vec<u8> {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_imperial();
    d.table_styles.push(TableStyle { name: "Parts".into(), header: header_on, ..TableStyle::default() });
    let mut cells: Vec<Vec<TableCell>> =
        (0..4).map(|r| (0..3).map(|c| TableCell { text: format!("{r}-{c}"), ..TableCell::default() }).collect()).collect();
    cells[0][0].merged = Some((1, 3));
    let table = Table {
        style: "Parts".into(),
        title: true,
        header: header_on,
        row_heights: vec![0.4; 4],
        col_widths: vec![2.0; 3],
        cells,
        ..Table::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Table(table)).unwrap();
    let bytes = cadcraft_io::write(&d, "parts.dwg").unwrap();
    let mut doc = acadrust::DwgReader::from_stream(std::io::Cursor::new(bytes)).read().unwrap();
    doc.version = version;
    let table = doc.entities_mut().find_map(|e| if let EntityType::Table(t) = e { Some(t) } else { None }).unwrap();
    table.common.extended_data = Default::default();
    edit(table);
    acadrust::DwgWriter::write_to_vec(&doc).unwrap()
}

fn row_kinds(bytes: &[u8]) -> Vec<String> {
    kinds_of(&table_of(&cadcraft_io::read(bytes, "parts.dwg").unwrap()))
}

fn kinds_of(t: &Table) -> Vec<String> {
    (0..t.row_heights.len()).map(|r| t.row_style(r).to_string()).collect()
}

/// Since DWG 2007 the file says of each row which cell style it has, whatever the table style's
/// own title and header settings are.
#[test]
fn each_row_gets_the_cell_style_the_file_gives_it() {
    for (numbers, kinds) in [
        ([1, 2, 3, 3], ["Title", "Header", "Data", "Data"]),
        ([1, 3, 3, 3], ["Title", "Data", "Data", "Data"]),
        ([2, 3, 2, 3], ["Header", "Data", "Header", "Data"]),
        // A cell style of the user's own is not taken for a header.
        ([1, 101, 3, 3], ["Title", "Data", "Data", "Data"]),
        ([101, 101, 101, 101], ["Title", "Data", "Data", "Data"]),
        // No row has a number: as the table style shows.
        ([0, 0, 0, 0], ["Title", "Header", "Data", "Data"]),
    ] {
        let bytes = foreign(acadrust::DxfVersion::AC1032, true, |t| {
            // The table's name is not read as the start of a row.
            t.name = "TABLEROW_BEGIN".into();
            for (row, n) in t.rows.iter_mut().zip(numbers) {
                row.style_id = n;
            }
        });
        assert_eq!(row_kinds(&bytes), kinds, "{numbers:?}");
        // Saved unedited, the table and a copy of it, which has no table content of its own, keep them.
        let mut d = cadcraft_io::read(&bytes, "parts.dwg").unwrap();
        let e = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().clone();
        d.add(&Space::Model, e.common.clone(), e.kind.clone()).unwrap();
        for name in ["parts.dxf", "parts.dwg"] {
            let saved = cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
            let tables: Vec<_> =
                saved.model.iter().filter_map(|e| if let EntityKind::Table(t) = &e.kind { Some(kinds_of(t)) } else { None }).collect();
            assert_eq!(tables, [kinds; 2], "{numbers:?} saved as {name}");
        }
    }
}

/// An older file has the rows its table style shows, unless the table suppresses them itself.
#[test]
fn an_older_table_has_the_header_row_its_style_shows() {
    let suppress = |t: &mut ForeignTable| {
        t.legacy_style_override =
            Some(acadrust::entities::table::LegacyTableStyleOverride { flags: 2, header_suppressed: Some(true), ..Default::default() });
    };
    let version = acadrust::DxfVersion::AC1018;
    assert_eq!(row_kinds(&foreign(version, true, |_| {})), ["Title", "Header", "Data", "Data"]);
    assert_eq!(row_kinds(&foreign(version, false, |_| {})), ["Title", "Data", "Data", "Data"]);
    assert_eq!(row_kinds(&foreign(version, true, suppress)), ["Title", "Data", "Data", "Data"]);
}
