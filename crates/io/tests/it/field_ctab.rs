//! #2412: a `CTAB` field shows the name of the layout being drawn, also in a block reference
//! (a title block inserted on many sheets), not the tab the file was saved on.

use std::sync::Arc;

use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
use cadcraft_doc::{Block, Common, Drawing, Entity, EntityKind, Handle, Insert, Layout, RawTag, Space, Text};
use cadcraft_geom::Vec3;
use cadcraft_render::{Options, build_plot};

const CODE: &str = "\\AcVar ctab \\f \"%tc1\"";

fn text(value: &str, y: f64) -> Text {
    Text {
        insert: Vec3::new(10.0, y, 0.0),
        align_pt: None,
        height: 5.0,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    }
}

fn tag(code: i32, value: &str) -> RawTag {
    RawTag { code, value: value.into() }
}

/// Gives the text `handle` a CTAB field that cached `MODEL`.
fn attach_field(d: &mut Drawing, handle: Handle) {
    let (dict, fields, field, child) = (d.new_handle(), d.new_handle(), d.new_handle(), d.new_handle());
    let object = |handle, kind: &str, tags| ForeignObject { handle, kind: kind.into(), tags };
    let f = Arc::make_mut(&mut d.foreign);
    f.entities.insert(handle, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    f.objects.push(object(dict, "DICTIONARY", vec![tag(5, &dict.hex()), tag(330, &handle.hex()), tag(3, "ACAD_FIELD"), tag(350, &fields.hex())]));
    f.objects.push(object(fields, "DICTIONARY", vec![tag(5, &fields.hex()), tag(330, &dict.hex()), tag(3, "TEXT"), tag(350, &field.hex())]));
    // As the reference app stores it: the text's field is a compound `_text` field whose code
    // points at its child field by index, and the child carries the variable.
    f.objects.push(object(
        field,
        "FIELD",
        vec![
            tag(5, &field.hex()),
            tag(330, &fields.hex()),
            tag(1, "_text"),
            tag(2, "%<\\_FldIdx 0>%"),
            tag(90, "1"),
            tag(360, &child.hex()),
            tag(97, "0"),
            tag(301, "MODEL"),
        ],
    ));
    f.objects.push(object(
        child,
        "FIELD",
        vec![tag(5, &child.hex()), tag(330, &field.hex()), tag(1, "AcVar"), tag(2, CODE), tag(90, "0"), tag(97, "0"), tag(301, "MODEL")],
    ));
}

/// Two sheets, each with a text and a reference to a title block holding a text. With `fields`
/// the texts say `MODEL` with a CTAB field; without, they say the sheet's name (the control).
fn sheets(fields: bool) -> Drawing {
    let mut d = Drawing::new_metric();
    for (k, name) in ["SHEET-01", "SHEET-02"].into_iter().enumerate() {
        d.layouts.push(Layout::new(name, 10 + k as u32));
        let shown = if fields { "MODEL" } else { name };
        let h = d.add(&Space::Paper(name.into()), Common::default(), EntityKind::Text(text(shown, 20.0))).unwrap();
        // Without fields each sheet's own block says its own name.
        let block_name = if fields { "TB".to_string() } else { format!("TB{k}") };
        if d.blocks.get(&block_name).is_none() {
            let bh = d.new_handle();
            let mut block = Block::new(&block_name);
            block.entities.push(Entity { handle: bh, common: Common::default(), kind: EntityKind::Text(text(shown, 0.0)) });
            if fields {
                attach_field(&mut d, bh);
            }
            d.blocks.insert(block_name.clone(), Arc::new(block));
        }
        let insert = Insert {
            block: block_name,
            insert: Vec3::new(0.0, 50.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        d.add(&Space::Paper(name.into()), Common::default(), EntityKind::Insert(insert)).unwrap();
        if fields {
            attach_field(&mut d, h);
        }
    }
    d
}

fn drawn(d: &Drawing, sheet: &str) -> String {
    let list = build_plot(d, &Space::Paper(sheet.into()), &Options::default());
    assert!(!list.verts.is_empty(), "{sheet} draws nothing");
    format!("{:?}{:?}", list.verts, list.tris)
}

#[test]
fn each_layout_shows_its_own_name_also_inside_a_block() {
    let (field, plain) = (sheets(true), sheets(false));
    for sheet in ["SHEET-01", "SHEET-02"] {
        assert_eq!(drawn(&field, sheet), drawn(&plain, sheet), "{sheet}");
    }
    assert_ne!(drawn(&field, "SHEET-01"), drawn(&field, "SHEET-02"));
}

#[test]
fn the_field_survives_a_dxf_round_trip() {
    let d = sheets(true);
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&back).as_bytes()).unwrap();
    for d in [&back, &again] {
        let fields: Vec<_> = d
            .layouts
            .iter()
            .flat_map(|l| l.entities.iter())
            .chain(d.blocks.values().flat_map(|b| b.entities.iter()))
            .filter_map(|e| d.foreign.text_field(e.handle))
            .collect();
        assert_eq!(fields.len(), 3, "{fields:?}");
        assert!(fields.iter().all(|f| f.code == format!("%<{CODE}>%") && f.cached == "MODEL"));
        for sheet in ["SHEET-01", "SHEET-02"] {
            assert_eq!(drawn(d, sheet), drawn(&sheets(false), sheet), "{sheet}");
        }
    }
}
