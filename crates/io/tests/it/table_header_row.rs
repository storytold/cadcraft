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
    foreign_of(3, version, header_on, edit)
}

/// [`foreign`] with `columns` columns; a single one has no merged cells.
fn foreign_of(columns: usize, version: acadrust::DxfVersion, header_on: bool, edit: impl FnOnce(&mut ForeignTable)) -> Vec<u8> {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_imperial();
    d.table_styles.push(TableStyle { name: "Parts".into(), header: header_on, ..TableStyle::default() });
    let mut cells: Vec<Vec<TableCell>> =
        (0..4).map(|r| (0..columns).map(|c| TableCell { text: format!("{r}-{c}"), ..TableCell::default() }).collect()).collect();
    cells[0][0].merged = (columns > 1).then_some((1, columns as u32));
    let table = Table {
        style: "Parts".into(),
        title: true,
        header: header_on,
        row_heights: vec![0.4; 4],
        col_widths: vec![2.0; columns],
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

/// An older table can give its title, header and data rows text heights in place of its style's
/// (#4438). A cell's own height goes before them.
#[test]
fn an_older_table_has_the_text_heights_it_gives_its_rows() {
    let heights = |flags: i32, row_heights: &[f64]| {
        let bytes = foreign(acadrust::DxfVersion::AC1018, true, |t| {
            t.legacy_style_override =
                Some(acadrust::entities::table::LegacyTableStyleOverride { flags, row_heights: row_heights.to_vec(), ..Default::default() });
            let mut own = acadrust::entities::table::CellStyle::new();
            own.legacy_override_bits = true;
            own.override_flags = 0x20;
            own.text_height = 0.7;
            t.rows[3].cells[0].style = Some(own);
        });
        let t = table_of(&cadcraft_io::read(&bytes, "parts.dwg").unwrap());
        t.cells.iter().map(|row| (row[0].text_height, row[1].text_height)).collect::<Vec<_>>()
    };
    let (title, header, data, own) = (Some(0.5), Some(0.4), Some(0.3), Some(0.7));
    assert_eq!(heights(0x70_0000, &[0.5, 0.4, 0.3]), [(title, title), (header, header), (data, data), (own, data)]);
    // Only the rows its flags name.
    assert_eq!(heights(0x50_0000, &[0.5, 0.3]), [(title, title), (None, None), (data, data), (own, data)]);
}

/// What an older table says of its title goes before the guess from the merged first row: a single
/// column has none. Its rows keep their text heights once another cell is changed.
#[test]
fn an_older_table_has_the_title_row_it_says() {
    let version = acadrust::DxfVersion::AC1018;
    let title_off = |off: bool, row_heights: &[f64]| {
        let flags = if row_heights.is_empty() { 1 } else { 0x70_0001 };
        let row_heights = row_heights.to_vec();
        move |t: &mut ForeignTable| {
            t.legacy_style_override =
                Some(acadrust::entities::table::LegacyTableStyleOverride { flags, title_suppressed: Some(off), row_heights, ..Default::default() });
        }
    };
    assert_eq!(row_kinds(&foreign(version, true, title_off(true, &[]))), ["Header", "Data", "Data", "Data"]);

    let bytes = foreign_of(1, version, true, title_off(false, &[0.5, 0.4, 0.3]));
    let check = |t: &Table, when: &str| {
        assert_eq!(kinds_of(t), ["Title", "Header", "Data", "Data"], "{when}");
        let heights: Vec<_> = t.cells.iter().map(|row| row[0].text_height).collect();
        assert_eq!(heights, [Some(0.5), Some(0.4), Some(0.3), Some(0.3)], "{when}");
    };
    let mut d = cadcraft_io::read(&bytes, "parts.dwg").unwrap();
    check(&table_of(&d), "as read");
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Table(_))).unwrap().handle;
    d.modify_entity(h, |e| {
        if let EntityKind::Table(t) = &mut e.kind {
            t.cells[3][0].text = "Washer".into();
        }
    })
    .unwrap();
    for name in ["parts.dxf", "parts.dwg"] {
        let saved = table_of(&cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap());
        assert_eq!(saved.cells[3][0].text, "Washer");
        check(&saved, name);
    }
}

/// A DWG since 2010 has no place for the text heights an older table gives its rows: saved
/// unedited, its cells have them.
#[test]
fn an_older_table_keeps_the_text_heights_of_its_rows_in_a_newer_dwg() {
    let bytes = foreign(acadrust::DxfVersion::AC1018, true, |t| {
        // The title and data rows; the header row has its style's.
        t.legacy_style_override =
            Some(acadrust::entities::table::LegacyTableStyleOverride { flags: 0x50_0000, row_heights: vec![0.5, 0.3], ..Default::default() });
        // A height of 0 is none: that cell has its row's.
        for (row, height) in [(2, 0.0), (3, 0.7)] {
            let mut own = acadrust::entities::table::CellStyle::new();
            own.legacy_override_bits = true;
            own.override_flags = 0x20;
            own.text_height = height;
            t.rows[row].cells[0].style = Some(own);
        }
    });
    let d = cadcraft_io::read(&bytes, "parts.dwg").unwrap();
    let heights = |t: &Table| t.cells.iter().map(|row| row.iter().map(|c| c.text_height).collect()).collect::<Vec<Vec<_>>>();
    let read = table_of(&d);
    assert_eq!(read.cells.iter().map(|row| row[0].text_height).collect::<Vec<_>>(), [Some(0.5), None, Some(0.3), Some(0.7)]);
    for version in [cadcraft_io::Version::R2004, cadcraft_io::Version::R2007, cadcraft_io::Version::R2010, cadcraft_io::Version::R2018] {
        let opts = cadcraft_io::SaveOptions { version: Some(version), binary: false };
        let saved = table_of(&cadcraft_io::read(&cadcraft_io::write_with(&d, "parts.dwg", &opts).unwrap(), "parts.dwg").unwrap());
        assert_eq!(heights(&saved), heights(&read), "{version:?}");
        assert_eq!(kinds_of(&saved), kinds_of(&read), "{version:?}");
    }
}
