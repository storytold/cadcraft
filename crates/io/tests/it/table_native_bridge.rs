//! Regression coverage for the ACAD_TABLE / DataLink fixes in the pinned DWG bridge.
//!
//! The upstream architecture reads and writes DWG through `craft-dwg`, which pins
//! `acadrust` 0.6.9 from the storytold fork. These tests build the native acadrust
//! document directly (instead of going through CADCraft's reduced table model), pass
//! it through the same DXF → DWG bridge CADCraft uses, and check the modern inline
//! table content: FIELD cells on an inactive layout and a linked cell plus its
//! Excel `CUSTOMDATA`/`DATAMAP` on a DataLink.

use std::io::Cursor;

use acadrust::entities::table::{CellValue, CellValueType, TableCellContentType, TableCustomData};
use acadrust::entities::{EntityType, Table};
use acadrust::fields::NewField;
use acadrust::objects::{ClassObject, ClassObjectData, DataLink, ObjectType};
use acadrust::types::{DxfVersion, Vector3};
use acadrust::{CadDocument, DwgReader, DxfReader, DxfWriter};

fn layout3_block(doc: &acadrust::CadDocument) -> acadrust::Handle {
    doc.objects
        .values()
        .find_map(|object| match object {
            ObjectType::Layout(layout) if layout.name == "Layout3" => Some(layout.block_record),
            _ => None,
        })
        .expect("Layout3 layout object")
}

fn table_in(doc: &acadrust::CadDocument) -> &Table {
    doc.entities()
        .find_map(|entity| match entity {
            EntityType::Table(table) => Some(table.as_ref()),
            _ => None,
        })
        .expect("ACAD_TABLE entity")
}

#[test]
fn table_fields_stay_inline_on_inactive_layout_through_craft_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut doc = CadDocument::with_version(DxfVersion::AC1032);
    doc.add_layout("Layout3").unwrap();
    let handle = doc.add_entity_to_layout(EntityType::Table(Box::new(Table::new(Vector3::ZERO, 1, 2))), "Layout3").unwrap();
    doc.build_table_block(
        handle,
        vec![
            (0, 0, "%<\\_FldIdx 0>%".into(), vec![NewField::new("\\AcSm Sheet.Title", "Sheet title")]),
            (0, 1, "%<\\_FldIdx 0>%".into(), vec![NewField::new("\\AcSm Sheet.Number", "Sheet number")]),
        ],
    )
    .expect("build table field cells");
    let before: Vec<_> = table_in(&doc).rows[0]
        .cells
        .iter()
        .map(|cell| {
            let content = cell.contents.first().expect("modern cell content");
            assert_eq!(content.content_type, TableCellContentType::Field);
            content.field_handle.expect("field handle")
        })
        .collect();
    assert_ne!(before[0], before[1]);

    // TABLECONTENT / TABLEGEOMETRY travel beside ACAD_TABLE in DXF; DWG keeps
    // them inline. The inactive Layout3 block must also keep explicit ownership.
    let dxf = DxfWriter::new(&doc).write_to_vec().expect("write DXF");
    let dxf_text = String::from_utf8_lossy(&dxf);
    assert!(dxf_text.lines().any(|line| line.trim() == "TABLECONTENT"), "DXF keeps the modern table content in a linked object");
    assert!(dxf_text.lines().any(|line| line.trim() == "TABLEGEOMETRY"), "DXF keeps the cell geometry in a linked object");
    let dwg = craft_dwg::dxf_to_dwg(&dxf).expect("DXF -> DWG through craft-dwg");
    let back = DwgReader::from_stream(Cursor::new(&dwg)).read().expect("read DWG");
    let block = layout3_block(&back);
    let table = table_in(&back);
    assert_ne!(back.header.paper_space_block_handle, block, "Layout3 is inactive");
    assert_eq!(table.common.owner_handle, block);
    assert_eq!(table.common.entity_mode, Some(0), "inactive layout uses owned mode, not active paper");
    assert_eq!((table.rows.len(), table.columns.len()), (1, 2));
    for (cell, expected) in table.rows[0].cells.iter().zip(&before) {
        let content = cell.contents.first().expect("inline modern cell content");
        assert_eq!(content.content_type, TableCellContentType::Field);
        assert_eq!(content.field_handle, Some(*expected), "inline FIELD handle survives the bridge");
    }
    assert_eq!(table.field_handles, before, "table field list names the inline handles");
    let mut field_list = Vec::new();
    let mut codes = Vec::new();
    for handle in &before {
        let Some(ObjectType::Field(field)) = back.objects.get(handle) else {
            panic!("FIELD object missing");
        };
        assert_eq!(field.evaluator_id, "_text");
        let child = field.child_fields.first().copied().expect("AcSm child");
        let Some(ObjectType::Field(child)) = back.objects.get(&child) else {
            panic!("child field missing");
        };
        assert_eq!(child.evaluator_id, "AcSm");
        field_list.extend([*handle, child.handle]);
        codes.push(child.code.clone());
    }
    codes.sort();
    assert_eq!(codes, ["\\AcSm Sheet.Number", "\\AcSm Sheet.Title"]);
    assert!(
        back.objects.values().any(|object| match object {
            ObjectType::FieldList(list) => list.fields == field_list,
            _ => false,
        }),
        "FIELDLIST names the same primary field handles the table cells use"
    );

    let dxf_back = craft_dwg::dwg_to_dxf(&dwg).expect("DWG -> DXF through craft-dwg");
    let back = DxfReader::from_reader(Cursor::new(dxf_back)).expect("DXF reader").read().expect("read DXF back");
    let table = table_in(&back);
    for (cell, expected) in table.rows[0].cells.iter().zip(&before) {
        assert_eq!(cell.contents[0].content_type, TableCellContentType::Field);
        assert_eq!(cell.contents[0].field_handle, Some(*expected));
    }
}

fn cell_value(mut value: CellValue, flags: i32) -> CellValue {
    value.flags = flags;
    value
}

#[test]
fn linked_cell_and_acexcel_data_map_stay_inline_through_craft_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut doc = CadDocument::with_version(DxfVersion::AC1032);
    let connection = "Quantities.xlsx!Sheet1";
    let mut date = CellValue::new();
    date.value_type = CellValueType::Date;
    date.raw_type_code = 8;
    date.data_size = 16;
    date.binary_value = (0u8..16).collect();
    let link_handle = doc.allocate_handle();
    let mut link = ClassObject::new(ClassObjectData::DataLink(DataLink {
        data_adapter: "AcExcel".into(),
        description: "Quantities".into(),
        tooltip: "Quantities.xlsx".into(),
        connection_string: connection.into(),
        option: 2,
        update_option: 0x041c_0001,
        flags: 1,
        year: 2026,
        month: 11,
        day: 1,
        hour: 12,
        data_map: vec![
            TableCustomData { name: "ACEXCEL_UPDATEOPTIONS".into(), value: cell_value(CellValue::integer(0x041c_0001), 6) },
            TableCustomData { name: "ACEXCEL_CONNECTION_STRING".into(), value: cell_value(CellValue::text(connection), 6) },
            TableCustomData { name: "ACEXCEL_SOURCEDATE".into(), value: cell_value(date, 6) },
        ],
        ..DataLink::default()
    }));
    link.handle = link_handle;
    link.owner = doc.header.named_objects_dict_handle;
    doc.objects.insert(link_handle, ObjectType::ClassObject(link));

    let mut linked = Table::new(Vector3::ZERO, 1, 1);
    linked.set_cell_text(0, 0, "OLD");
    let anchor = &mut linked.rows[0].cells[0];
    anchor.has_linked_data = true;
    anchor.data_link_handle = Some(link_handle);
    anchor.data_link_rows = 1;
    anchor.data_link_columns = 1;
    doc.add_entity(EntityType::Table(Box::new(linked))).unwrap();

    let assert_bridge = |doc: &acadrust::CadDocument, label: &str| {
        let table = table_in(doc);
        let anchor = &table.rows[0].cells[0];
        assert!(anchor.has_linked_data, "{label}: linked anchor is inline");
        assert_eq!(anchor.contents.len(), 1);
        assert_eq!(anchor.contents[0].content_type, TableCellContentType::Value);
        assert_eq!(anchor.contents[0].value.display(), "OLD");
        let Some(link_handle) = anchor.data_link_handle else { panic!("{label}: no DataLink handle") };
        assert_eq!((anchor.data_link_rows, anchor.data_link_columns), (1, 1));
        let link = doc
            .objects
            .iter()
            .find_map(|(handle, object)| match object {
                ObjectType::ClassObject(ClassObject { data: ClassObjectData::DataLink(link), .. }) if *handle == link_handle => Some(link),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label}: DATALINK object missing"));
        assert_eq!(link.data_adapter, "AcExcel");
        assert_eq!(link.connection_string, connection);
        assert_eq!(link.update_option, 0x041c_0001);
        assert_eq!(link.option, 2, "{label}: DWG-only HAS_DATA_MAP bit is stripped");
        let names: Vec<_> = link.data_map.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, ["ACEXCEL_UPDATEOPTIONS", "ACEXCEL_CONNECTION_STRING", "ACEXCEL_SOURCEDATE"], "{label}: raw ACEXCEL map entries survive");
        assert_eq!(link.data_map[0].value.numeric_value as i64, 0x041c_0001);
        assert_eq!(link.data_map[0].value.flags, 6);
        assert_eq!(link.data_map[1].value.text, connection);
        assert_eq!(link.data_map[1].value.flags, 6);
        assert_eq!(link.data_map[2].value.raw_type_code, 8);
        assert_eq!(link.data_map[2].value.flags, 6);
        assert_eq!(link.data_map[2].value.binary_value, (0u8..16).collect::<Vec<_>>());
    };

    let dxf = DxfWriter::new(&doc).write_to_vec().expect("write DXF");
    let dwg = craft_dwg::dxf_to_dwg(&dxf).expect("DXF -> DWG through craft-dwg");
    let back = DwgReader::from_stream(Cursor::new(&dwg)).read().expect("read DWG");
    assert_bridge(&back, "DWG");
    let dxf_back = craft_dwg::dwg_to_dxf(&dwg).expect("DWG -> DXF through craft-dwg");
    let back = DxfReader::from_reader(Cursor::new(dxf_back)).expect("DXF reader").read().expect("read DXF back");
    assert_bridge(&back, "DXF roundtrip");
}
