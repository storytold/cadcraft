//! #2412: a `CTAB` field shows the name of the layout being drawn, also in a block reference
//! (a title block inserted on many sheets), not the tab the file was saved on.

use std::sync::Arc;

use cadcraft_doc::foreign::{ForeignExtra, ForeignObject, is_handle_group};
use cadcraft_doc::{Block, Common, Drawing, Entity, EntityKind, Handle, Insert, Layout, RawTag, Space, Text, Unknown};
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
    let dict = field_objects(d, handle, CODE, "MODEL");
    Arc::make_mut(&mut d.foreign).entities.insert(handle, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
}

/// The extension dictionary objects of a compound field over `code` that cached `shown`, owned by
/// `handle`; returns the dictionary.
fn field_objects(d: &mut Drawing, handle: Handle, code: &str, shown: &str) -> Handle {
    let (dict, fields, field, child) = (d.new_handle(), d.new_handle(), d.new_handle(), d.new_handle());
    let object = |handle, kind: &str, tags| ForeignObject { handle, kind: kind.into(), tags };
    let f = Arc::make_mut(&mut d.foreign);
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
            tag(301, ""),
        ],
    ));
    f.objects.push(object(
        child,
        "FIELD",
        vec![tag(5, &child.hex()), tag(330, &field.hex()), tag(1, "AcVar"), tag(2, code), tag(90, "0"), tag(97, "0"), tag(301, shown)],
    ));
    dict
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

/// An object dropped and added again (a clip or filter rewrite) keeps the count but moves the
/// objects after it: the lookups still find the fields.
#[test]
fn a_field_is_found_after_the_objects_were_reordered_at_the_same_count() {
    let mut d = sheets(true);
    let texts: Vec<Handle> =
        d.layouts.iter().flat_map(|l| l.entities.iter()).filter(|e| matches!(e.kind, EntityKind::Text(_))).map(|e| e.handle).collect();
    assert_eq!(texts.len(), 2);
    // The first look builds the handle index.
    assert!(texts.iter().all(|h| d.foreign.text_field(*h).is_some()));
    let f = Arc::make_mut(&mut d.foreign);
    let first = f.objects.remove(0);
    f.objects.push(first);
    for h in &texts {
        let field = d.foreign.text_field(*h);
        assert_eq!(field.map(|f| f.cached), Some("MODEL".into()), "{h:?}");
    }
}

/// A field with no cached text shows the tab until its text is edited, and the edit is still
/// there after a save and a reopen: the field is saved with the text it was loaded with.
#[test]
fn an_edit_to_an_uncached_field_survives_save_and_reopen() {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let space = Space::Paper("S1".into());
    let h = d.add(&space, Common::default(), EntityKind::Text(text("MODEL", 20.0))).unwrap();
    let dict = field_objects(&mut d, h, CODE, "");
    Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    let text_of =
        |d: &Drawing| d.layouts.iter().flat_map(|l| l.entities.iter()).find_map(|e| matches!(e.kind, EntityKind::Text(_)).then_some(e.handle));
    let shown = |d: &Drawing, value: &str| d.foreign.text_field(text_of(d)?)?.text_for(value, "S1");
    let mut loaded = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(shown(&loaded, "MODEL").as_deref(), Some("S1"));
    assert_eq!(shown(&loaded, "HELLO"), None);
    // Edit the text, save, reopen: the tab name must not show over the edit.
    let th = text_of(&loaded).unwrap();
    loaded
        .modify_entity(th, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.value = "HELLO".into();
            }
        })
        .unwrap();
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&loaded).as_bytes()).unwrap();
    assert_eq!(shown(&again, "HELLO"), None, "the edit is kept");
    let ah = text_of(&again).unwrap();
    assert!(again.foreign.text_field(ah).is_none(), "an edited field is saved as plain text");
    assert!(again.foreign.objects.iter().all(|o| o.kind != "FIELD"), "its field objects are gone");
    assert!(matches!(&again.entity(ah).map(|e| &e.kind), Some(EntityKind::Text(t)) if t.value == "HELLO"));
}

/// The field of a text read from a file, with `shown` cached in its child field and `value` as
/// the text: returns the drawing as read and the text's handle.
fn loaded_text(code: &str, value: &str) -> (Drawing, Handle) {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text(value, 20.0))).unwrap();
    let dict = field_objects(&mut d, h, code, "");
    Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let th = back.layouts.iter().flat_map(|l| l.entities.iter()).find_map(|e| matches!(e.kind, EntityKind::Text(_)).then_some(e.handle)).unwrap();
    (back, th)
}

fn edit(d: &mut Drawing, h: Handle, value: &str) {
    d.modify_entity(h, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            t.value = value.into();
        }
    })
    .unwrap();
}

/// An empty text with a field of no cached text shows the tab; once it is edited the edit shows,
/// in the session and after a save and reopen.
#[test]
fn an_edit_of_an_empty_uncached_field_text_stays() {
    let (mut d, h) = loaded_text(CODE, "");
    let shown = |d: &Drawing, h: Handle, v: &str| d.foreign.text_field(h).and_then(|f| f.text_for(v, "S1"));
    assert_eq!(shown(&d, h, "").as_deref(), Some("S1"));
    edit(&mut d, h, "HELLO");
    assert_eq!(shown(&d, h, "HELLO"), None, "in the session");
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let ah = again.layouts.iter().flat_map(|l| l.entities.iter()).find_map(|e| matches!(e.kind, EntityKind::Text(_)).then_some(e.handle)).unwrap();
    assert_eq!(shown(&again, ah, "HELLO"), None, "after reopening");
    assert!(matches!(&again.entity(ah).map(|e| &e.kind), Some(EntityKind::Text(t)) if t.value == "HELLO"));
}

fn mtext(contents: &str) -> cadcraft_doc::MText {
    cadcraft_doc::MText {
        insert: Vec3::new(10.0, 20.0, 0.0),
        height: 2.5,
        width: 50.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: contents.into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    }
}

fn mtext_sheet(contents: &str, code: Option<&str>) -> Drawing {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::MText(mtext(contents))).unwrap();
    if let Some(code) = code {
        let dict = field_objects(&mut d, h, code, "");
        Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    }
    cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap()
}

#[test]
fn uncached_mtext_shows_the_sheet_until_edited_and_keeps_the_edit_on_reopen() {
    for (contents, expected) in [("", "S1"), ("MODEL", "S1"), (r"{\C1;MODEL}", r"{\C1;S1}")] {
        let mut d = mtext_sheet(contents, Some(CODE));
        assert_eq!(drawn(&d, "S1"), drawn(&mtext_sheet(expected, None), "S1"), "{contents}");
        let h = d.layouts.iter().flat_map(|l| l.entities.iter()).find(|e| matches!(e.kind, EntityKind::MText(_))).unwrap().handle;
        d.modify_entity(h, |e| {
            if let EntityKind::MText(m) = &mut e.kind {
                m.contents = "MODEL-EDIT".into();
            }
        })
        .unwrap();
        let edited = drawn(&mtext_sheet("MODEL-EDIT", None), "S1");
        assert_eq!(drawn(&d, "S1"), edited);
        let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
        assert_eq!(drawn(&again, "S1"), edited);
        assert_eq!(fields_left(&again), 0);
    }
}

#[test]
fn editing_mtext_does_not_remove_an_unrecognized_uncached_field() {
    let mut d = mtext_sheet("FILE", Some(r"\AcVar filename"));
    let h = d.layouts.iter().flat_map(|l| l.entities.iter()).find(|e| matches!(e.kind, EntityKind::MText(_))).unwrap().handle;
    d.modify_entity(h, |e| {
        if let EntityKind::MText(m) = &mut e.kind {
            m.contents = "TITLE".into();
        }
    })
    .unwrap();
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(drawn(&again, "S1"), drawn(&mtext_sheet("TITLE", None), "S1"));
    assert_eq!(fields_left(&again), fields_left(&d));
}

/// An unknown format with no cached text shows the tab, also after a file is read.
#[test]
fn an_unknown_format_without_cached_text_shows_the_tab_after_reading() {
    let (d, h) = loaded_text("\\AcVar ctab \\f \"%tc5\"", "X");
    assert_eq!(d.foreign.text_field(h).and_then(|f| f.text_for("X", "S1")).as_deref(), Some("S1"));
}

/// Saving a file with no edits leaves its FIELD objects as they were (group order included).
#[test]
fn an_unedited_field_is_written_unchanged() {
    let (d, _) = loaded_text(CODE, "MODEL");
    let fields = |d: &Drawing| -> Vec<Vec<(i32, String)>> {
        d.foreign
            .objects
            .iter()
            .filter(|o| o.kind == "FIELD")
            .map(|o| o.tags.iter().filter(|t| !matches!(t.code, 5 | 330 | 360)).map(|t| (t.code, t.value.clone())).collect())
            .collect()
    };
    let before = fields(&d);
    assert_eq!(before.len(), 2);
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(fields(&again), before);
}

/// Objects added or removed after the first lookup: the index follows, and lookups still
/// find the fields.
#[test]
fn a_field_is_found_after_the_object_count_changed() {
    let mut d = sheets(true);
    let texts: Vec<Handle> =
        d.layouts.iter().flat_map(|l| l.entities.iter()).filter(|e| matches!(e.kind, EntityKind::Text(_))).map(|e| e.handle).collect();
    assert!(texts.iter().all(|h| d.foreign.text_field(*h).is_some()));
    let extra = d.new_handle();
    let f = Arc::make_mut(&mut d.foreign);
    f.objects.insert(0, ForeignObject { handle: extra, kind: "DICTIONARY".into(), tags: vec![tag(5, &extra.hex())] });
    assert!(texts.iter().all(|h| d.foreign.text_field(*h).is_some()), "added");
    let f = Arc::make_mut(&mut d.foreign);
    f.objects.retain(|o| o.handle != extra);
    let gone = f.entities.get(&texts[0]).and_then(|x| x.xdict);
    f.objects.retain(|o| Some(o.handle) != gone);
    assert_eq!(texts.iter().filter(|h| d.foreign.text_field(**h).is_some()).count(), 1, "removed: one field lost its dictionary");
    // A clone starts with its own index and finds what is there.
    let copy = (*d.foreign).clone();
    assert_eq!(texts.iter().filter(|h| copy.text_field(**h).is_some()).count(), 1);
}

/// A compound field none of whose children cached text has nothing to compare with: it is
/// evaluated, also with literal text around its marks.
#[test]
fn a_compound_field_whose_children_cached_nothing_is_evaluated() {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("Sheet MODEL", 20.0))).unwrap();
    let dict = field_objects(&mut d, h, CODE, "");
    let f = Arc::make_mut(&mut d.foreign);
    for o in f.objects.iter_mut().filter(|o| o.kind == "FIELD" && o.tags.iter().any(|t| t.code == 2 && t.value.contains("_FldIdx"))) {
        for t in o.tags.iter_mut().filter(|t| t.code == 2) {
            t.value = "Sheet %<\\_FldIdx 0>%".into();
        }
    }
    f.entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    let field = d.foreign.text_field(h).unwrap();
    assert_eq!(&*field.cached, "");
    assert_eq!(field.text_for("anything", "S1").as_deref(), Some("Sheet S1"));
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
        assert!(fields.iter().all(|f| *f.code == format!("%<{CODE}>%") && &*f.cached == "MODEL"));
        for sheet in ["SHEET-01", "SHEET-02"] {
            assert_eq!(drawn(d, sheet), drawn(&sheets(false), sheet), "{sheet}");
        }
    }
}

/// One sheet with a text of `value` (and a CTAB field that cached `MODEL` when `field`).
fn one_sheet(name: &str, value: &str, field: bool) -> Drawing {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new(name, 10));
    let h = d.add(&Space::Paper(name.into()), Common::default(), EntityKind::Text(text(value, 20.0))).unwrap();
    if field {
        attach_field(&mut d, h);
    }
    d
}

#[test]
fn an_edited_text_keeps_what_it_was_edited_to() {
    let edited = one_sheet("SHEET-01", "EDITED", true);
    let plain = one_sheet("SHEET-01", "EDITED", false);
    assert_eq!(drawn(&edited, "SHEET-01"), drawn(&plain, "SHEET-01"));
    // The control: the same field on the text it cached shows the sheet.
    assert_ne!(drawn(&one_sheet("SHEET-01", "MODEL", true), "SHEET-01"), drawn(&one_sheet("SHEET-01", "MODEL", false), "SHEET-01"));
}

#[test]
fn the_extents_take_the_room_of_the_name_the_field_shows() {
    let name = "A-LONG-SHEET-NAME-0001";
    let space = Space::Paper(name.into());
    let (field, cached) = (one_sheet(name, "MODEL", true), one_sheet(name, "MODEL", false));
    assert!(field.extents(&space).width() > cached.extents(&space).width() * 1.5);
    // The same box as the text it shows (the field is a plain text in the control).
    assert_eq!(field.extents(&space).width(), one_sheet(name, &name.to_uppercase(), false).extents(&space).width());
    // On Model the cached name is what shows.
    let model = Drawing::new_metric();
    assert!(model.extents(&Space::Model).is_empty());
}

#[test]
fn an_attribute_field_shows_the_layout_too() {
    let attrib_sheet = |fields: bool, value: &str| {
        let mut d = Drawing::new_metric();
        d.layouts.push(Layout::new("SHEET-01", 10));
        let mut block = Block::new("TB");
        block.entities.push(Entity { handle: d.new_handle(), common: Common::default(), kind: EntityKind::Text(text("x", 0.0)) });
        d.blocks.insert("TB".into(), Arc::new(block));
        let attrib = cadcraft_doc::Attrib {
            tag: "Sheet".into(),
            text: text(value, 0.0),
            invisible: false,
            constant: false,
            prompt: String::new(),
            props: Default::default(),
            multiline: None,
            modes: Default::default(),
        };
        let insert = Insert {
            block: "TB".into(),
            insert: Vec3::new(0.0, 50.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: vec![attrib],
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        let h = d.add(&Space::Paper("SHEET-01".into()), Common::default(), EntityKind::Insert(insert)).unwrap();
        if fields {
            let dict = field_objects(&mut d, h, CODE, "MODEL");
            let key = ("ATTRIB".to_string(), format!("{}/SHEET/0", h.hex()));
            Arc::make_mut(&mut d.foreign).records.insert(key, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
        }
        d
    };
    let (field, shown) = (attrib_sheet(true, "MODEL"), attrib_sheet(false, "SHEET-01"));
    assert_eq!(drawn(&field, "SHEET-01"), drawn(&shown, "SHEET-01"));
    assert_ne!(drawn(&field, "SHEET-01"), drawn(&attrib_sheet(false, "MODEL"), "SHEET-01"));
    let space = Space::Paper("SHEET-01".into());
    assert!(field.extents(&space).width() > attrib_sheet(false, "MODEL").extents(&space).width());
}

#[test]
fn a_hostile_field_stays_bounded() {
    // A field code of many child marks over a long child: expanded, it would be megabytes.
    let mut d = one_sheet("S", "MODEL", false);
    let h = d.layouts.iter().flat_map(|l| l.entities.iter()).next().unwrap().handle;
    let child_code = format!("\\AcVar ctab {}", " ".repeat(2000));
    let dict = field_objects(&mut d, h, &child_code, "MODEL");
    // Point the compound field's code at its child 3000 times.
    let f = Arc::make_mut(&mut d.foreign);
    for o in f.objects.iter_mut().filter(|o| o.kind == "FIELD" && o.tags.iter().any(|t| t.code == 2 && t.value.starts_with("%<"))) {
        for t in o.tags.iter_mut().filter(|t| t.code == 2) {
            t.value = "%<\\_FldIdx 0>%".repeat(3000);
        }
    }
    f.entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let kept = back.layouts.iter().flat_map(|l| l.entities.iter()).filter_map(|e| back.foreign.text_field(e.handle)).map(|f| f.code.len()).max();
    assert!(kept.is_none_or(|n| n <= 64 * 1024), "{kept:?}");
    let _ = drawn(&back, "S");
    let _ = back.extents(&Space::Paper("S".into()));
}

#[test]
fn a_field_a_writer_left_the_cached_text_out_of_is_evaluated() {
    let mut d = one_sheet("SHEET-01", "whatever the writer put", false);
    let h = d.layouts.iter().flat_map(|l| l.entities.iter()).next().unwrap().handle;
    let dict = field_objects(&mut d, h, CODE, "");
    Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    assert_eq!(d.foreign.text_field(h).map(|f| f.cached), Some("".into()));
    assert_eq!(drawn(&d, "SHEET-01"), drawn(&one_sheet("SHEET-01", "SHEET-01", false), "SHEET-01"));
}

/// The handle of the compound `_text` field object of a drawing with one such field.
fn top_of(d: &Drawing) -> Handle {
    d.foreign.objects.iter().find(|o| o.kind == "FIELD" && o.tags.iter().any(|t| t.code == 1 && t.value == "_text")).unwrap().handle
}

fn object_mut(d: &mut Drawing, h: Handle) -> &mut ForeignObject {
    Arc::make_mut(&mut d.foreign).objects.iter_mut().find(|o| o.handle == h).unwrap()
}

/// A text with an uncached field, written and read back after `prepare` changed the objects; the
/// text is then edited, and the drawing saved and read again. Returns that drawing and the text.
fn edited_after(prepare: impl FnOnce(&mut Drawing, Handle, Handle)) -> (Drawing, Handle) {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 20.0))).unwrap();
    let dict = field_objects(&mut d, h, CODE, "");
    Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    prepare(&mut d, h, dict);
    let mut back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let th = back.layouts.iter().flat_map(|l| l.entities.iter()).find_map(|e| matches!(e.kind, EntityKind::Text(_)).then_some(e.handle)).unwrap();
    edit(&mut back, th, "HELLO");
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&back).as_bytes()).unwrap();
    let ah = again.layouts.iter().flat_map(|l| l.entities.iter()).find_map(|e| matches!(e.kind, EntityKind::Text(_)).then_some(e.handle)).unwrap();
    (again, ah)
}

fn kept_edit(d: &Drawing, h: Handle) -> bool {
    d.foreign.text_field(h).is_none()
        && d.foreign.objects.iter().all(|o| o.kind != "FIELD")
        && matches!(&d.entity(h).map(|e| &e.kind), Some(EntityKind::Text(t)) if t.value == "HELLO")
}

/// A miss in the handle index at an unchanged count (an object replaced by one with another
/// handle) is looked up again after a rebuild.
#[test]
fn an_object_replaced_at_the_same_count_is_found() {
    let mut d = sheets(true);
    let h = d.layouts.iter().flat_map(|l| l.entities.iter()).find(|e| matches!(e.kind, EntityKind::Text(_))).unwrap().handle;
    assert!(d.foreign.text_field(h).is_some());
    let xdict = d.foreign.entities.get(&h).and_then(|e| e.xdict).unwrap();
    let fresh = d.new_handle();
    let f = Arc::make_mut(&mut d.foreign);
    let at = f.objects.iter().position(|o| o.handle == xdict).unwrap();
    let mut o = f.objects.remove(at);
    o.handle = fresh;
    o.tags.retain(|t| t.code != 5);
    f.objects.push(o);
    f.entities.get_mut(&h).unwrap().xdict = Some(fresh);
    assert!(d.foreign.text_field(h).is_some());
}

/// A text with an uncached field and the objects `prepare` added, as read from a file. The drawing
/// is saved, read, edited and saved again, which must leave the text showing the edit. The drawing
/// returned is the one before the save with the field dropped from it as the writer drops it: the
/// reader keeps no emptied or unreferenced dictionary, so what the drop leaves of them shows
/// only here.
fn dropped_after(prepare: impl FnOnce(&mut Drawing, Handle, Handle)) -> Drawing {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 20.0))).unwrap();
    let dict = field_objects(&mut d, h, CODE, "");
    Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    prepare(&mut d, h, dict);
    let (_, again, texts) = saved_after_an_edit(&d);
    assert!(shows_edit(&again, texts[0]), "the reopened text shows the edit and no field");
    Arc::make_mut(&mut d.foreign).drop_text_field(h);
    d
}

/// The reopened text shows the edit and has no field, whatever was left of its objects.
fn shows_edit(d: &Drawing, h: Handle) -> bool {
    d.foreign.text_field(h).is_none() && matches!(&d.entity(h).map(|e| &e.kind), Some(EntityKind::Text(t)) if t.value == "HELLO")
}

/// A field too large to take whole (very many children it owns) stays whole but inactive: taken
/// apart from its dictionary it would not be written.
#[test]
fn a_field_with_very_many_children_is_left_as_it_is() {
    let (mut d, _, _) = one_field();
    let top = top_of(&d);
    let extra: Vec<Handle> = (0..20_000).map(|_| d.new_handle()).collect();
    for &c in &extra {
        Arc::make_mut(&mut d.foreign).objects.push(ForeignObject {
            handle: c,
            kind: "XRECORD".into(),
            tags: vec![tag(5, &c.hex()), tag(330, &top.hex())],
        });
    }
    let o = object_mut(&mut d, top);
    let at = o.tags.iter().position(|t| t.code == 97).unwrap();
    o.tags.splice(at..at, extra.iter().map(|c| tag(360, &c.hex())));

    let (saved, again, texts) = saved_after_an_edit(&d);
    assert!(shows_edit(&again, texts[0]), "the edit survives reopening");
    assert_eq!(fields_written(&saved), 2);
    assert_eq!(again.foreign.objects.iter().filter(|o| o.kind == "XRECORD").count(), 20_000);
}

/// A field with very many links to nothing is looked at within bounds, and stays whole but inactive.
#[test]
fn a_field_with_very_many_dangling_links_is_left_as_it_is() {
    let (mut d, _, _) = one_field();
    let top = top_of(&d);
    let o = object_mut(&mut d, top);
    let at = o.tags.iter().position(|t| t.code == 97).unwrap();
    o.tags.splice(at..at, (0..100_000u64).map(|n| tag(360, &format!("{:X}", 0x900_000 + n))));

    let (saved, again, texts) = saved_after_an_edit(&d);
    assert!(shows_edit(&again, texts[0]), "the edit survives reopening");
    assert_eq!(fields_written(&saved), 2);
}

/// A field dictionary that names no owner is detached from the edited text whether it is
/// hard-linked (its objects go too) or soft-linked (its objects stay), and the edit shows after a
/// save and read-back.
#[test]
fn a_field_dictionary_with_no_owner_is_detached_by_either_link() {
    for link in [360, 350] {
        let unowned = move |d: &mut Drawing, _: Handle, dict: Handle| {
            let fields = d
                .foreign
                .objects
                .iter()
                .find(|o| o.handle != dict && o.kind == "DICTIONARY" && o.tags.iter().any(|t| t.value == "TEXT"))
                .unwrap()
                .handle;
            let fo = object_mut(d, fields);
            fo.tags.retain(|t| t.code != 330);
            let o = object_mut(d, dict);
            for t in o.tags.iter_mut().filter(|t| t.code == 350) {
                t.code = link;
            }
        };
        let (again, h) = edited_after(unowned);
        assert!(shows_edit(&again, h), "link {link}");
        // The hard link takes the field objects with the dictionary; the soft link leaves them.
        let kept = dropped_after(unowned);
        let fields_left = kept.foreign.objects.iter().any(|o| o.kind == "FIELD");
        assert_eq!(fields_left, link == 350, "link {link}");
    }
}

/// The drawing's field list does not keep naming the fields that went with an edited text.
#[test]
fn the_field_list_loses_the_dropped_fields() {
    let d = dropped_after(|d, _, _| {
        let (top, other) = (top_of(d), d.new_handle());
        let child = d.foreign.objects.iter().find(|o| o.kind == "FIELD" && o.handle != top).unwrap().handle;
        let (list, nod) = (d.new_handle(), d.new_handle());
        let tags = vec![
            tag(5, &list.hex()),
            tag(102, "{ACAD_REACTORS"),
            tag(330, &nod.hex()),
            tag(102, "}"),
            tag(330, &nod.hex()),
            tag(100, "AcDbIdSet"),
            tag(90, "3"),
            tag(330, &top.hex()),
            tag(330, &other.hex()),
            tag(330, &child.hex()),
            tag(100, "AcDbFieldList"),
            tag(3, "0"),
        ];
        Arc::make_mut(&mut d.foreign).objects.push(ForeignObject { handle: list, kind: "FIELDLIST".into(), tags });
    });
    let list = d.foreign.objects.iter().find(|o| o.kind == "FIELDLIST").unwrap();
    let after = list.tags.iter().skip_while(|t| t.code != 90).collect::<Vec<_>>();
    assert_eq!(after.iter().filter(|t| t.code == 330).count(), 1, "{after:?}");
    assert_eq!(after.first().map(|t| t.value.as_str()), Some("1"));
    assert!(after.iter().any(|t| t.code == 100 && t.value == "AcDbFieldList"), "the rest of the list stays");
}

/// A group between the `ACAD_FIELD` key and its handle does not hide the field from the edit.
#[test]
fn a_group_between_the_field_key_and_its_handle_does_not_hide_it() {
    fn grouped(d: &mut Drawing, _: Handle, dict: Handle) {
        let other = d.new_handle().hex();
        let o = object_mut(d, dict);
        let at = o.tags.iter().position(|t| t.code == 3).unwrap();
        o.tags.insert(at + 1, tag(280, "0"));
        // Another entry keeps the dictionary alive, so the group's fate shows.
        o.tags.extend([tag(3, "ACAD_OTHER"), tag(350, &other)]);
    }
    let (again, h) = edited_after(grouped);
    assert!(kept_edit(&again, h));
    // The group between the key and the handle is the dictionary's own and stays.
    let d = dropped_after(grouped);
    let (h, extra) = d.foreign.entities.iter().find_map(|(h, e)| e.xdict.map(|x| (*h, x))).expect("the dictionary stays");
    assert!(d.foreign.text_field(h).is_none());
    let o = d.foreign.objects.iter().find(|o| o.handle == extra).expect("the dictionary object");
    assert!(o.tags.iter().any(|t| t.code == 280));
    assert!(o.tags.iter().all(|t| t.value != "ACAD_FIELD"));
    assert!(o.tags.iter().any(|t| t.value == "ACAD_OTHER"));
}

/// A file that puts the `ACAD_FIELD` key before the dictionary's own groups keeps those groups
/// when the field is dropped.
#[test]
fn a_field_key_before_the_dictionary_groups_keeps_them() {
    let mut own = None;
    let early = |d: &mut Drawing, _: Handle, dict: Handle| {
        let (other, x) = (d.new_handle().hex(), d.new_handle());
        own = Some(x);
        // The dictionary's own extension dictionary, which it owns.
        Arc::make_mut(&mut d.foreign).objects.push(ForeignObject {
            handle: x,
            kind: "DICTIONARY".into(),
            tags: vec![tag(5, &x.hex()), tag(330, &dict.hex())],
        });
        // What the other entry names, so that a save keeps the entry.
        Arc::make_mut(&mut d.foreign).objects.push(ForeignObject {
            handle: Handle::parse_hex(&other).unwrap(),
            kind: "XRECORD".into(),
            tags: vec![tag(5, &other), tag(330, &dict.hex())],
        });
        let o = object_mut(d, dict);
        let at = o.tags.iter().position(|t| t.code == 3).unwrap();
        let key = o.tags.remove(at);
        o.tags.insert(0, key);
        o.tags.insert(1, tag(102, "{ACAD_REACTORS"));
        o.tags.insert(2, tag(330, "1F"));
        o.tags.insert(3, tag(102, "}"));
        o.tags.insert(4, tag(102, "{ACAD_XDICTIONARY"));
        o.tags.insert(5, tag(360, &x.hex()));
        o.tags.insert(6, tag(102, "}"));
        o.tags.insert(7, tag(281, "1"));
        o.tags.extend([tag(3, "ACAD_OTHER"), tag(350, &other)]);
    };
    let d = dropped_after(early);
    assert!(d.foreign.objects.iter().any(|o| Some(o.handle) == own), "the dictionary's own extension dictionary stays");
    assert!(d.foreign.objects.iter().all(|o| o.kind != "FIELD"), "the field went");
    let (h, extra) = d.foreign.entities.iter().find_map(|(h, e)| e.xdict.map(|x| (*h, x))).expect("the dictionary stays");
    assert!(d.foreign.text_field(h).is_none());
    let o = d.foreign.objects.iter().find(|o| o.handle == extra).expect("the dictionary object");
    let opened = o.tags.iter().filter(|t| t.code == 102 && t.value.starts_with('{')).count();
    let closed = o.tags.iter().filter(|t| t.code == 102 && t.value == "}").count();
    assert!(opened >= 1 && opened == closed, "the reactor groups stay balanced");
    assert!(o.tags.iter().any(|t| t.code == 5), "the dictionary keeps its handle");
    assert!(o.tags.iter().any(|t| t.code == 330 && t.value == "1F"), "the dictionary keeps its reactor");
    assert!(o.tags.iter().any(|t| t.code == 360 && own.is_some_and(|x| t.value == x.hex())), "the dictionary keeps its own link");
    assert!(o.tags.iter().any(|t| t.code == 281), "the dictionary keeps its flags");
    assert!(o.tags.iter().all(|t| t.value != "ACAD_FIELD"));
}

/// A group a file opens after the `ACAD_FIELD` key and never closes does not hide the field.
#[test]
fn an_unclosed_group_before_the_field_handle_does_not_hide_it() {
    fn unclosed(d: &mut Drawing, _: Handle, dict: Handle) {
        let other = d.new_handle().hex();
        let o = object_mut(d, dict);
        let at = o.tags.iter().position(|t| t.code == 3).unwrap();
        o.tags.insert(at + 1, tag(102, "{ACAD_REACTORS"));
        o.tags.extend([tag(3, "ACAD_OTHER"), tag(350, &other)]);
    }
    let (again, h) = edited_after(unclosed);
    assert!(shows_edit(&again, h));
    let d = dropped_after(unclosed);
    assert!(d.foreign.objects.iter().all(|o| o.kind != "FIELD"), "the field went");
    let o = d.foreign.objects.iter().find(|o| o.tags.iter().any(|t| t.value == "ACAD_OTHER")).expect("the dictionary stays");
    assert!(o.tags.iter().all(|t| t.value != "ACAD_FIELD"));
}

/// A group a file leaves open after the `ACAD_FIELD` key does not make its own link pass for
/// the field's: the field is dropped and the group's dictionary stays.
#[test]
fn an_unclosed_extension_group_before_the_field_handle_keeps_its_link() {
    let mut own = None;
    let open_group = |d: &mut Drawing, _: Handle, dict: Handle| {
        let (other, x) = (d.new_handle().hex(), d.new_handle());
        own = Some(x);
        Arc::make_mut(&mut d.foreign).objects.push(ForeignObject {
            handle: x,
            kind: "DICTIONARY".into(),
            tags: vec![tag(5, &x.hex()), tag(330, &dict.hex())],
        });
        let o = object_mut(d, dict);
        let at = o.tags.iter().position(|t| t.code == 3).unwrap();
        o.tags.insert(at + 1, tag(102, "{ACAD_XDICTIONARY"));
        o.tags.insert(at + 2, tag(360, &x.hex()));
        o.tags.extend([tag(3, "ACAD_OTHER"), tag(350, &other)]);
    };
    let d = dropped_after(open_group);
    assert!(d.foreign.objects.iter().all(|o| o.kind != "FIELD"), "the field went");
    assert!(d.foreign.objects.iter().any(|o| Some(o.handle) == own), "the group's dictionary stays");
    let o = d.foreign.objects.iter().find(|o| o.tags.iter().any(|t| t.value == "ACAD_OTHER")).expect("the dictionary stays");
    assert!(o.tags.iter().any(|t| t.code == 360 && own.is_some_and(|x| t.value == x.hex())), "the group's link stays");
}

/// An `ACAD_FIELD` key with no handle of its own does not take the link of a closed group after
/// it: nothing the group names is removed.
#[test]
fn a_field_key_without_a_handle_does_not_take_a_group_link() {
    let mut own = None;
    let bare = |d: &mut Drawing, _: Handle, dict: Handle| {
        let (other, x) = (d.new_handle().hex(), d.new_handle());
        own = Some(x);
        Arc::make_mut(&mut d.foreign).objects.push(ForeignObject {
            handle: x,
            kind: "DICTIONARY".into(),
            tags: vec![tag(5, &x.hex()), tag(330, &dict.hex())],
        });
        let o = object_mut(d, dict);
        let at = o.tags.iter().position(|t| t.code == 3).unwrap();
        // The key's own handle goes; a closed group takes its place.
        o.tags.remove(at + 1);
        o.tags.splice(at + 1..at + 1, [tag(102, "{ACAD_XDICTIONARY"), tag(360, &x.hex()), tag(102, "}")]);
        o.tags.extend([tag(3, "ACAD_OTHER"), tag(350, &other)]);
    };
    let d = dropped_after(bare);
    assert!(d.foreign.objects.iter().any(|o| Some(o.handle) == own), "the group's dictionary stays");
    let o = d.foreign.objects.iter().find(|o| o.tags.iter().any(|t| t.value == "ACAD_OTHER")).expect("the dictionary stays");
    assert!(o.tags.iter().any(|t| t.code == 360 && own.is_some_and(|x| t.value == x.hex())), "the group's link stays");
}

/// A link from a field dictionary to an object the field does not own is not followed.
#[test]
fn a_link_to_a_shared_object_is_not_followed() {
    let mut shared = None;
    let d = dropped_after(|d, _, dict| {
        let (s, nod) = (d.new_handle(), d.new_handle());
        shared = Some(s);
        Arc::make_mut(&mut d.foreign).objects.push(ForeignObject {
            handle: s,
            kind: "DICTIONARY".into(),
            tags: vec![tag(5, &s.hex()), tag(330, &nod.hex()), tag(3, "ACAD_GROUP"), tag(350, &nod.hex())],
        });
        let fields =
            d.foreign.objects.iter().find(|o| o.handle != dict && o.kind == "DICTIONARY" && o.tags.iter().any(|t| t.value == "TEXT")).unwrap().handle;
        let o = object_mut(d, fields);
        o.tags.push(tag(3, "SHARED"));
        o.tags.push(tag(350, &s.hex()));
    });
    assert!(d.foreign.objects.iter().any(|o| Some(o.handle) == shared), "the shared dictionary went");
    assert!(d.foreign.objects.iter().all(|o| o.kind != "FIELD"), "the fields went");
}

/// An `ACAD_FIELD` key with no handle, followed by an extension dictionary group that is never
/// closed: the group's link is the dictionary's own, not the field's. It is not read as a field,
/// and dropping a field (as saving an edited text does) keeps it.
#[test]
fn an_unclosed_extension_group_without_a_field_handle_is_no_field() {
    /// Leaves the key of `dict` with no handle and an unclosed group linking the returned
    /// dictionary.
    fn held(d: &mut Drawing, dict: Handle, looks_like_a_field: bool) -> Handle {
        let (x, field) = (d.new_handle(), d.new_handle());
        let top = top_of(d);
        let mut tags = vec![tag(5, &x.hex()), tag(330, &dict.hex())];
        if looks_like_a_field {
            tags.extend([tag(3, "TEXT"), tag(360, &field.hex())]);
        }
        let f = Arc::make_mut(&mut d.foreign);
        f.objects.push(ForeignObject { handle: x, kind: "DICTIONARY".into(), tags });
        let code = f.objects.iter().find(|o| o.handle == top).unwrap().tags.clone();
        if looks_like_a_field {
            f.objects.push(ForeignObject { handle: field, kind: "FIELD".into(), tags: code });
        }
        let o = object_mut(d, dict);
        let at = o.tags.iter().position(|t| t.code == 3).unwrap();
        o.tags.remove(at + 1);
        o.tags.extend([tag(102, "{ACAD_XDICTIONARY"), tag(360, &x.hex())]);
        x
    }
    for looks_like_a_field in [false, true] {
        let mut own = None;
        let d = dropped_after(|d, h, dict| {
            own = Some(held(d, dict, looks_like_a_field));
            assert!(d.foreign.text_field(h).is_none(), "the group's link read as a field");
        });
        assert!(d.foreign.objects.iter().any(|o| Some(o.handle) == own), "the group's dictionary went ({looks_like_a_field})");
    }
    // Through a file: an edit and a save keep it.
    let (again, h) = edited_after(|d, _, dict| {
        held(d, dict, true);
    });
    assert!(shows_edit(&again, h));
    assert!(again.foreign.objects.iter().any(|o| o.kind == "DICTIONARY" && o.tags.iter().any(|t| t.code == 3 && t.value == "TEXT")));
}

/// An `ACAD_FIELD` entry that names something other than a field dictionary removes nothing.
#[test]
fn an_entry_that_names_no_field_dictionary_removes_nothing() {
    let mut other = None;
    let d = dropped_after(|d, _, dict| {
        let x = d.new_handle();
        other = Some(x);
        Arc::make_mut(&mut d.foreign).objects.push(ForeignObject {
            handle: x,
            kind: "DICTIONARY".into(),
            tags: vec![tag(5, &x.hex()), tag(330, &dict.hex())],
        });
        let o = object_mut(d, dict);
        let at = o.tags.iter().position(|t| t.code == 3).unwrap();
        o.tags[at + 1] = tag(360, &x.hex());
    });
    assert!(d.foreign.objects.iter().any(|o| Some(o.handle) == other), "the named dictionary went");
}

/// Two texts may link one extension dictionary: dropping the field of one leaves it, and all its
/// objects, to the other.
#[test]
fn dropping_a_shared_field_only_unlinks_that_text() {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let space = Space::Paper("S1".into());
    let a = d.add(&space, Common::default(), EntityKind::Text(text("MODEL", 20.0))).unwrap();
    let b = d.add(&space, Common::default(), EntityKind::Text(text("MODEL", 40.0))).unwrap();
    // Uncached, so that an edit of the text is what drops its field on save.
    let dict = field_objects(&mut d, a, CODE, "");
    for h in [a, b] {
        Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    }
    let (saved, again, texts) = saved_after_an_edit(&d);
    assert!(shows_edit(&again, texts[0]));
    assert!(again.foreign.text_field(texts[1]).is_some(), "the other text keeps its field");
    assert_eq!(fields_written(&saved), 2);
    assert_eq!(dangling(&again), []);
}

/// Gives `other` an extension dictionary of its own whose `ACAD_FIELD` entry names the field
/// dictionary that `dict` names.
fn name_the_same_fields(d: &mut Drawing, other: Handle, dict: Handle) -> (Handle, Handle) {
    let fields = object_mut(d, dict).tags.iter().find(|t| t.code == 350).and_then(|t| Handle::parse_hex(&t.value)).unwrap();
    let second = d.new_handle();
    let f = Arc::make_mut(&mut d.foreign);
    f.objects.push(ForeignObject {
        handle: second,
        kind: "DICTIONARY".into(),
        tags: vec![tag(5, &second.hex()), tag(330, &other.hex()), tag(3, "ACAD_FIELD"), tag(350, &fields.hex())],
    });
    f.entities.insert(other, ForeignExtra { xdict: Some(second), ..ForeignExtra::default() });
    (second, fields)
}

/// The handle groups of the kept objects and of the groups entities keep, and the extension
/// dictionary links of entities and records, that name a handle nothing has.
fn dangling(d: &Drawing) -> Vec<(String, i32, String)> {
    let entities = || d.layouts.iter().flat_map(|l| l.entities.iter()).chain(d.model.iter()).chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    let mut held: std::collections::HashSet<Handle> = d.foreign.objects.iter().map(|o| o.handle).collect();
    held.extend(d.foreign.handles.keys().chain(d.foreign.targets.keys()).copied());
    held.extend(entities().map(|e| e.handle));
    held.insert(Handle(0));
    let mut missing = Vec::new();
    let mut check = |of: Handle, tags: &[RawTag]| {
        for t in tags.iter().filter(|t| is_handle_group(t.code)) {
            if !Handle::parse_hex(&t.value).is_some_and(|h| held.contains(&h)) {
                missing.push((of.hex(), t.code, t.value.clone()));
            }
        }
    };
    for o in &d.foreign.objects {
        check(o.handle, &o.tags);
    }
    for e in entities() {
        check(e.handle, &e.common.xdata);
        if let EntityKind::Unknown(u) = &e.kind {
            check(e.handle, &u.tags);
        }
    }
    for x in d.foreign.entities.values().chain(d.foreign.records.values()).filter_map(|x| x.xdict) {
        if !d.foreign.objects.iter().any(|o| o.handle == x) {
            missing.push(("xdict".to_string(), 360, x.hex()));
        }
    }
    missing
}

fn fields_left(d: &Drawing) -> usize {
    d.foreign.objects.iter().filter(|o| o.kind == "FIELD").count()
}

/// The texts of the layouts, in order.
fn texts_of(d: &Drawing) -> Vec<Handle> {
    d.layouts.iter().flat_map(|l| l.entities.iter()).filter(|e| matches!(e.kind, EntityKind::Text(_))).map(|e| e.handle).collect()
}

/// A sheet with a text `MODEL` that has an uncached field; returns the text and its extension
/// dictionary.
fn one_field() -> (Drawing, Handle, Handle) {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 20.0))).unwrap();
    let dict = field_objects(&mut d, h, CODE, "");
    Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    (d, h, dict)
}

/// `d` saved and read, its first text edited, and saved again: the written file, and what it
/// reads as with the texts of its layouts.
fn saved_after_an_edit(d: &Drawing) -> (String, Drawing, Vec<Handle>) {
    let mut back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
    let first = texts_of(&back)[0];
    edit(&mut back, first, "HELLO");
    let saved = cadcraft_io::write_dxf(&back);
    let again = cadcraft_io::read_dxf(saved.as_bytes()).unwrap();
    let texts = texts_of(&again);
    (saved, again, texts)
}

/// How many `FIELD` objects a written file holds.
fn fields_written(dxf: &str) -> usize {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    lines.chunks(2).filter(|pair| pair == &["0", "FIELD"]).count()
}

/// The extension dictionary the field dictionary of `d` names as its owner.
fn owner_of_the_fields(d: &Drawing) -> String {
    let o = d.foreign.objects.iter().find(|o| o.kind == "DICTIONARY" && o.tags.iter().any(|t| t.code == 3 && t.value == "TEXT"));
    o.and_then(|o| o.tags.iter().find(|t| t.code == 330)).map(|t| t.value.clone()).unwrap_or_default()
}

/// Two extension dictionaries may name one field dictionary, which only one of them owns:
/// editing the owning text leaves the field to the other, whose dictionary now owns it.
#[test]
fn a_field_dictionary_another_text_names_is_kept() {
    let (mut d, _, dict) = one_field();
    let b = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 40.0))).unwrap();
    name_the_same_fields(&mut d, b, dict);

    let (saved, again, texts) = saved_after_an_edit(&d);
    assert!(shows_edit(&again, texts[0]));
    assert!(again.foreign.text_field(texts[1]).is_some(), "the other text keeps its field through a save");
    assert_eq!(fields_written(&saved), 2);
    let second = again.foreign.entities.get(&texts[1]).and_then(|x| x.xdict).map(Handle::hex);
    assert_eq!(Some(owner_of_the_fields(&again)), second, "the field dictionary is owned by the other text's");
    assert_eq!(dangling(&again), []);
}

/// Editing the text that does not own the shared field dictionary takes its dictionary out of the
/// field dictionary's reactors, where the file listed it.
#[test]
fn an_edited_sharer_leaves_the_field_dictionarys_reactors() {
    let (mut d, _, dict) = one_field();
    let b = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 40.0))).unwrap();
    let (second, fields) = name_the_same_fields(&mut d, b, dict);
    let o = object_mut(&mut d, fields);
    let at = o.tags.iter().position(|t| t.code == 330).unwrap();
    let reactors = [tag(102, "{ACAD_REACTORS"), tag(330, &dict.hex()), tag(330, &second.hex()), tag(102, "}")];
    o.tags.splice(at..at, reactors);

    let mut back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let texts = texts_of(&back);
    edit(&mut back, texts[1], "HELLO");
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&back).as_bytes()).unwrap();
    let texts = texts_of(&again);
    assert!(shows_edit(&again, texts[1]));
    assert!(again.foreign.text_field(texts[0]).is_some());
    assert_eq!(dangling(&again), []);
}

/// Holds `linked` in a record of the named object dictionary, so that it is written and read back.
fn held_by_a_record(d: &mut Drawing, linked: Handle) {
    let (x, root) = (d.new_handle(), d.new_handle());
    let f = Arc::make_mut(&mut d.foreign);
    f.targets.insert(root, ("NOD".into(), String::new()));
    f.dictionary.push(("HOLDER".into(), x));
    f.objects.push(ForeignObject { handle: x, kind: "XRECORD".into(), tags: vec![tag(5, &x.hex()), tag(330, &root.hex()), tag(360, &linked.hex())] });
}

/// Keep linked objects without letting the field replace the edit, even after rebuilding the index.
fn assert_linked_objects_survive(d: &Drawing) {
    let (saved, again, texts) = saved_after_an_edit(d);
    assert!(shows_edit(&again, texts[0]), "the edit survives reopening");
    assert_eq!(fields_written(&saved), 2, "the linked field is written");
    let rebuilt = (*again.foreign).clone();
    assert!(rebuilt.text_field(texts[0]).is_none());
    let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&again).as_bytes()).unwrap();
    assert!(shows_edit(&reopened, texts_of(&reopened)[0]));
    assert_eq!(fields_left(&reopened), 2);
    assert_eq!(dangling(&reopened), []);
    assert_eq!(dangling(&again), []);
}

/// A field under the dictionary that something else links stays intact but inactive.
#[test]
fn a_child_field_linked_from_elsewhere_is_kept() {
    let (mut d, _, _) = one_field();
    let linked = d.foreign.objects.iter().find(|o| o.tags.iter().any(|t| t.code == 1 && t.value == "AcVar")).unwrap().handle;
    held_by_a_record(&mut d, linked);
    assert_linked_objects_survive(&d);
}

#[test]
fn a_shared_field_keeps_the_dictionary_its_xdata_names() {
    let (mut d, _, dict) = one_field();
    let b = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 40.0))).unwrap();
    let (_, fields) = name_the_same_fields(&mut d, b, dict);
    object_mut(&mut d, fields).tags.extend([tag(1001, "MYAPP"), tag(1005, &dict.hex())]);
    assert_linked_objects_survive(&d);
}

/// An edited text looked at later can turn out to keep the shared field; the dictionary the
/// field's extended data names then stays too, whichever of the two texts that is.
#[test]
fn a_sharer_kept_later_keeps_the_dictionary_the_xdata_names() {
    for named in [0, 1] {
        let (mut d, _, dict) = one_field();
        let b = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 40.0))).unwrap();
        let (second, fields) = name_the_same_fields(&mut d, b, dict);
        let (xdata, held) = if named == 0 { (dict, second) } else { (second, dict) };
        object_mut(&mut d, fields).tags.extend([tag(1001, "MYAPP"), tag(1005, &xdata.hex())]);
        held_by_a_record(&mut d, held);
        let texts = texts_of(&d);
        Arc::make_mut(&mut d.foreign).drop_fields(&texts, &[], std::iter::empty(), None);
        assert_eq!(dangling(&d), [], "named {named}");
    }
}

#[test]
fn a_nested_dictionary_survives_removing_the_last_named_field() {
    let (mut d, _, dict) = one_field();
    let x = d.new_handle();
    object_mut(&mut d, dict).tags.extend([tag(102, "{ACAD_XDICTIONARY"), tag(360, &x.hex()), tag(102, "}")]);
    Arc::make_mut(&mut d.foreign).objects.push(ForeignObject {
        handle: x,
        kind: "DICTIONARY".into(),
        tags: vec![tag(5, &x.hex()), tag(330, &dict.hex()), tag(1001, "MYAPP"), tag(1000, "nested data")],
    });
    let (_, again, texts) = saved_after_an_edit(&d);
    assert!(shows_edit(&again, texts[0]));
    assert!(again.foreign.objects.iter().any(|o| o.tags.iter().any(|t| t.value == "nested data")));
}

/// An extension dictionary something else owns too is left as it is, with its text's link.
#[test]
fn a_linked_extension_dictionary_survives_without_overriding_the_edit() {
    let (mut d, _, dict) = one_field();
    held_by_a_record(&mut d, dict);
    assert_linked_objects_survive(&d);
}

#[test]
fn an_edited_text_keeps_the_dictionary_its_xdata_names() {
    let (mut d, h, dict) = one_field();
    d.modify_entity(h, |e| e.common.xdata = vec![tag(1001, "MYAPP"), tag(1005, &dict.hex())]).unwrap();
    assert_linked_objects_survive(&d);
}

/// A field linked from a group an entity keeps (a table cell of an entity CADCraft doesn't model,
/// or a handle in another application's extended data) survives without evaluating over the edit.
#[test]
fn a_field_an_entity_links_is_kept() {
    let table = |field: Handle| {
        let tags = vec![tag(100, "AcDbMyTable"), tag(344, &field.hex())];
        (Common::default(), EntityKind::Unknown(Unknown { dxf_type: "MYTABLE".into(), tags, graphics: Vec::new() }))
    };
    let xdata = |field: Handle| {
        let common = Common { xdata: vec![tag(1001, "MYAPP"), tag(1005, &field.hex())], ..Common::default() };
        (common, EntityKind::Text(text("other", 60.0)))
    };
    let links: [&dyn Fn(Handle) -> (Common, EntityKind); 2] = [&table, &xdata];
    for link in links {
        let (mut d, _, _) = one_field();
        let (common, kind) = link(top_of(&d));
        d.add(&Space::Paper("S1".into()), common, kind).unwrap();
        assert_linked_objects_survive(&d);
    }
}

/// An extension dictionary with no entry is not kept for what only its own contents say: a
/// drawing without fields reads and saves the same objects.
#[test]
fn an_empty_extension_dictionary_with_a_stale_record_is_not_kept() {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("plain", 20.0))).unwrap();
    let (dict, x) = (d.new_handle(), d.new_handle());
    let f = Arc::make_mut(&mut d.foreign);
    f.objects.push(ForeignObject { handle: dict, kind: "DICTIONARY".into(), tags: vec![tag(5, &dict.hex()), tag(330, &h.hex())] });
    f.objects.push(ForeignObject { handle: x, kind: "XRECORD".into(), tags: vec![tag(5, &x.hex()), tag(330, &dict.hex())] });
    f.entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    let bytes = cadcraft_io::write_dxf(&d);
    let read = cadcraft_io::read_dxf(bytes.as_bytes()).unwrap();
    assert!(read.foreign.objects.iter().all(|o| o.kind != "XRECORD"), "the stale record is not kept");
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&read).as_bytes()).unwrap();
    assert_eq!(again.foreign.objects.len(), read.foreign.objects.len());
}

/// Three texts name one field dictionary. Editing its owner leaves the field to the other two;
/// editing all three removes it.
#[test]
fn a_field_dictionary_three_texts_name_survives_their_edits() {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let space = Space::Paper("S1".into());
    let texts: Vec<Handle> =
        (0..3).map(|k| d.add(&space, Common::default(), EntityKind::Text(text("MODEL", 20.0 * f64::from(k)))).unwrap()).collect();
    let dict = field_objects(&mut d, texts[0], CODE, "");
    Arc::make_mut(&mut d.foreign).entities.insert(texts[0], ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    for &other in &texts[1..] {
        name_the_same_fields(&mut d, other, dict);
    }

    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let held = texts_of(&back);
    assert!(held.iter().all(|&h| back.foreign.text_field(h).is_some()));
    for (edited, expected, fields) in [(1, [false, true, true], 2), (3, [false, false, false], 0)] {
        let mut some = back.clone();
        for &h in held.iter().take(edited) {
            edit(&mut some, h, "HELLO");
        }
        let saved = cadcraft_io::write_dxf(&some);
        let again = cadcraft_io::read_dxf(saved.as_bytes()).unwrap();
        let after = texts_of(&again);
        assert!(after.iter().take(edited).all(|&h| shows_edit(&again, h)));
        let kept: Vec<bool> = after.iter().map(|&h| again.foreign.text_field(h).is_some()).collect();
        assert_eq!(kept, expected, "{edited} edited");
        assert_eq!(fields_written(&saved), fields, "{edited} edited");
        assert_eq!(fields_left(&again), fields, "{edited} edited");
        assert_eq!(dangling(&again), [], "{edited} edited");
    }
}

/// `dxf` with the attribute's extension dictionary owned by the attribute, as a file stores it:
/// an attribute has no handle in the drawing, so only the written file can name it.
fn owned_by_the_attribute(dxf: &str) -> String {
    let mut lines: Vec<&str> = dxf.lines().collect();
    let (mut kind, mut handle, mut attribute, mut dictionary) = ("", "", None, None);
    for i in (0..lines.len().saturating_sub(1)).step_by(2) {
        let (code, value) = (lines[i].trim(), lines[i + 1]);
        match code {
            "0" => kind = value,
            "5" => handle = value,
            "360" if kind == "ATTRIB" => (attribute, dictionary) = (Some(handle), Some(value)),
            "330" if kind == "DICTIONARY" && Some(handle) == dictionary => lines[i + 1] = attribute.unwrap(),
            _ => {}
        }
    }
    assert!(attribute.is_some(), "the file has the attribute's dictionary");
    lines.join("\n") + "\n"
}

fn attribute_sheet(nth: usize) -> (Drawing, Handle, Handle) {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    d.blocks.insert("TB".into(), Arc::new(Block::new("TB")));
    let attrib = cadcraft_doc::Attrib {
        tag: "Sheet".into(),
        text: text("MODEL", 0.0),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    let insert = Insert {
        block: "TB".into(),
        insert: Vec3::new(0.0, 50.0, 0.0),
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: vec![attrib; nth + 1],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Insert(insert)).unwrap();
    let dict = field_objects(&mut d, h, CODE, "");
    let key = cadcraft_doc::field::attrib_key(h, "Sheet", nth);
    Arc::make_mut(&mut d.foreign).records.insert(key, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    (d, h, dict)
}

#[test]
fn a_shared_dictionary_moves_between_a_text_and_the_second_attribute_with_the_same_tag() {
    for attribute_owns in [true, false] {
        let (mut d, _, dict) = attribute_sheet(1);
        let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 20.0))).unwrap();
        Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
        let root = object_mut(&mut d, dict);
        root.tags.iter_mut().find(|t| t.code == 330).unwrap().value = h.hex();
        let mut file = cadcraft_io::write_dxf(&d);
        if attribute_owns {
            file = owned_by_the_attribute(&file);
        }
        let mut back = cadcraft_io::read_dxf(file.as_bytes()).unwrap();
        let insert_of =
            |d: &Drawing| d.layouts.iter().flat_map(|l| l.entities.iter()).find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
        let ih = insert_of(&back);
        let th = texts_of(&back)[0];
        assert!(back.foreign.attrib_field(ih, "Sheet", 1).is_some());
        assert!(back.foreign.text_field(th).is_some());
        if attribute_owns {
            back.modify_entity(ih, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    i.attribs[1].text.value = "HELLO".into();
                }
            })
            .unwrap();
        } else {
            edit(&mut back, th, "HELLO");
        }
        let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&back).as_bytes()).unwrap();
        let f = &again.foreign;
        let ih = insert_of(&again);
        let th = texts_of(&again)[0];
        assert_eq!(f.text_field(th).is_some(), attribute_owns);
        assert_eq!(f.attrib_field(ih, "Sheet", 1).is_some(), !attribute_owns);
        let key = cadcraft_doc::field::attrib_key(ih, "Sheet", 1);
        let (owner, extra) =
            if attribute_owns { (th, &f.entities[&th]) } else { (*f.handles.iter().find(|(_, k)| **k == key).unwrap().0, &f.records[&key]) };
        let root = f.objects.iter().find(|o| Some(o.handle) == extra.xdict).unwrap();
        assert_eq!(root.tags.iter().find(|t| t.code == 330).unwrap().value, owner.hex());
    }
}

/// An attribute with a field of no cached text shows the tab until it is edited; the edit shows,
/// and is saved as plain text.
#[test]
fn an_edit_to_an_uncached_attribute_field_is_kept() {
    let (d, _, _) = attribute_sheet(0);
    let insert_of = |d: &Drawing| d.layouts.iter().flat_map(|l| l.entities.iter()).find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
    let shown = |d: &Drawing, value: &str| d.foreign.attrib_field(insert_of(d), "Sheet", 0).and_then(|f| f.text_for(value, "S1"));
    let file = owned_by_the_attribute(&cadcraft_io::write_dxf(&d));
    let mut loaded = cadcraft_io::read_dxf(file.as_bytes()).unwrap();
    assert_eq!(shown(&loaded, "MODEL").as_deref(), Some("S1"));
    assert_eq!(shown(&loaded, "HELLO"), None, "the edit shows");
    let ih = insert_of(&loaded);
    loaded
        .modify_entity(ih, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs[0].text.value = "HELLO".into();
            }
        })
        .unwrap();
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&loaded).as_bytes()).unwrap();
    assert!(again.foreign.attrib_field(insert_of(&again), "Sheet", 0).is_none(), "saved as plain text");
    assert!(again.foreign.objects.iter().all(|o| o.kind != "FIELD"), "its field objects are gone");
}

const LONG_SHEET: &str = "SHEET-A-VERY-LONG-LAYOUT-NAME-0001";

/// A reference on `LONG_SHEET` to a block whose constant attribute definition says `MODEL`
/// through a CTAB field (with `field`), and the reference's handle.
fn constant_field_reference(field: bool) -> (Drawing, Handle) {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new(LONG_SHEET, 10));
    let ah = d.new_handle();
    let def = cadcraft_doc::Attrib {
        tag: "Sheet".into(),
        text: text("MODEL", 0.0),
        invisible: false,
        constant: true,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    let mut block = Block::new("TB");
    block.entities.push(Entity { handle: ah, common: Common::default(), kind: EntityKind::AttDef(def) });
    d.blocks.insert("TB".into(), Arc::new(block));
    if field {
        attach_field(&mut d, ah);
    }
    let insert = Insert {
        block: "TB".into(),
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
    let h = d.add(&Space::Paper(LONG_SHEET.into()), Common::default(), EntityKind::Insert(insert)).unwrap();
    (d, h)
}

#[test]
fn a_constant_attribute_field_is_bounded_as_the_tab_shows_it() {
    let space = Space::Paper(LONG_SHEET.into());
    let (field, plain) = (constant_field_reference(true).0, constant_field_reference(false).0);
    assert!(field.extents(&space).width() > 2.0 * plain.extents(&space).width());
}

/// A constant attribute definition with a field of no cached text shows the tab until it is
/// edited; the edit shows, and is saved as plain text.
#[test]
fn an_edit_to_an_uncached_constant_attribute_field_is_kept() {
    let (mut d, _) = constant_field_reference(false);
    let def_of = |d: &Drawing| d.blocks["TB"].entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().handle;
    let ah = def_of(&d);
    let dict = field_objects(&mut d, ah, CODE, "");
    Arc::make_mut(&mut d.foreign).entities.insert(ah, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    let shown = |d: &Drawing, value: &str| d.foreign.text_field(def_of(d)).and_then(|f| f.text_for(value, LONG_SHEET));
    let mut loaded = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert!(shown(&loaded, "MODEL").is_some(), "the loaded value shows the tab");
    let lh = def_of(&loaded);
    let block = Arc::make_mut(loaded.blocks.get_mut("TB").unwrap());
    assert!(block.entities.modify(lh, |e| {
        if let EntityKind::AttDef(a) = &mut e.kind {
            a.text.value = "REV A".into();
        }
    }));
    assert_eq!(shown(&loaded, "REV A"), None, "the edit shows");
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&loaded).as_bytes()).unwrap();
    assert!(again.foreign.text_field(def_of(&again)).is_none(), "saved as plain text");
}

fn change_multiline(d: &mut Drawing, constant: bool, change: impl Fn(&mut cadcraft_doc::Attrib)) {
    if constant {
        let block = Arc::make_mut(d.blocks.get_mut("TB").unwrap());
        let h = block.entities.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().handle;
        assert!(block.entities.modify(h, |e| {
            if let EntityKind::AttDef(a) = &mut e.kind {
                change(a);
            }
        }));
    } else {
        let h = d.layouts.iter().flat_map(|l| l.entities.iter()).find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
        d.modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                change(&mut i.attribs[0]);
            }
        })
        .unwrap();
    }
}

fn multiline_file(d: &Drawing) -> String {
    let options = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2018), binary: false };
    let file = String::from_utf8(cadcraft_io::write_with(d, "sheet.dxf", &options).unwrap()).unwrap();
    assert!(file.contains("Embedded Object"));
    file
}

fn multiline_sheet(constant: bool, value: &str, field: bool) -> Drawing {
    let mut d = if constant {
        let (mut d, _) = constant_field_reference(false);
        if field {
            let h = d.blocks["TB"].entities.iter().next().unwrap().handle;
            let dict = field_objects(&mut d, h, CODE, "");
            Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
        }
        d
    } else {
        let (mut d, _, _) = attribute_sheet(0);
        if !field {
            d.foreign = Arc::default();
        }
        d
    };
    change_multiline(&mut d, constant, |a| {
        a.text.value = value.into();
        a.multiline = Some(cadcraft_doc::MultilineAttrib { mtext: mtext(&format!(r"{{\C1;{value}}}")), read_as: value.into() });
    });
    let file = multiline_file(&d);
    let file = if field && !constant { owned_by_the_attribute(&file) } else { file };
    cadcraft_io::read_dxf(file.as_bytes()).unwrap()
}

#[test]
fn formatted_multiline_fields_on_attributes() {
    check_formatted_field(false);
}

#[test]
fn formatted_multiline_fields_on_constant_definitions() {
    check_formatted_field(true);
}

fn check_formatted_field(constant: bool) {
    let tab = if constant { LONG_SHEET } else { "S1" };
    let d = multiline_sheet(constant, "MODEL", true);
    assert!(fields_left(&d) > 0);
    assert_eq!(drawn(&d, tab), drawn(&multiline_sheet(constant, tab, false), tab), "constant={constant}");
    for edit_value in [false, true] {
        let edit = |a: &mut cadcraft_doc::Attrib| {
            if edit_value {
                a.text.value = "REV A".into();
            } else {
                a.multiline.as_mut().unwrap().mtext.contents = r"{\C2;REV B}".into();
            }
        };
        let mut edited = d.clone();
        change_multiline(&mut edited, constant, edit);
        let mut control = multiline_sheet(constant, "MODEL", false);
        change_multiline(&mut control, constant, edit);
        assert_eq!(drawn(&edited, tab), drawn(&control, tab));
        let again = cadcraft_io::read_dxf(multiline_file(&edited).as_bytes()).unwrap();
        assert_eq!(fields_left(&again), 0);
        assert_eq!(drawn(&again, tab), drawn(&control, tab));
    }
}

/// Block boxes measured for one tab are not used for the next.
#[test]
fn viewport_bounds_forget_the_blocks_when_the_tab_changes() {
    let (d, h) = constant_field_reference(true);
    let e = d.entity(h).unwrap();
    let mut measured = cadcraft_doc::ViewportBounds::new(&[]).on_tab("A");
    let short = measured.entity_bounds(&d, e);
    let long = measured.on_tab(LONG_SHEET).entity_bounds(&d, e);
    assert!(long.width() > 2.0 * short.width(), "{short:?} {long:?}");
}

/// An edited text's own links to its field, other than the entry that names it, still count: the
/// field stays rather than leave them naming nothing.
#[test]
fn a_field_its_own_text_links_again_is_kept() {
    let (mut d, _, dict) = one_field();
    let top = top_of(&d);
    let o = object_mut(&mut d, dict);
    o.tags.extend([tag(3, "MYKEY"), tag(350, &top.hex())]);
    assert_linked_objects_survive(&d);

    let (mut d, h, _) = one_field();
    let xdata = vec![tag(1001, "MYAPP"), tag(1005, &top_of(&d).hex())];
    d.modify_entity(h, |e| e.common.xdata = xdata).unwrap();
    assert_linked_objects_survive(&d);
}

/// A field dictionary that names no owner, hard-linked by the edited text, goes to the text that
/// still names it, which keeps its field.
#[test]
fn an_unowned_hard_linked_field_dictionary_goes_to_the_text_that_stays() {
    for owner in [Some("0"), None] {
        let (mut d, _, dict) = one_field();
        let b = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 40.0))).unwrap();
        let (second, fields) = name_the_same_fields(&mut d, b, dict);
        let o = object_mut(&mut d, fields);
        o.tags.retain(|t| t.code != 330);
        if let Some(owner) = owner {
            o.tags.insert(1, tag(330, owner));
        }
        object_mut(&mut d, dict).tags.iter_mut().filter(|t| t.code == 350).for_each(|t| t.code = 360);

        let (saved, again, texts) = saved_after_an_edit(&d);
        assert!(shows_edit(&again, texts[0]), "{owner:?}");
        assert!(again.foreign.text_field(texts[1]).is_some(), "{owner:?}: the other text keeps its field");
        assert_eq!(fields_written(&saved), 2, "{owner:?}");
        assert_eq!(owner_of_the_fields(&again), again.foreign.entities.get(&texts[1]).and_then(|x| x.xdict).unwrap().hex(), "{owner:?}");
        assert_eq!(dangling(&again), [], "{owner:?}");
        assert_ne!(second.0, 0);
    }
}

/// Many texts whose fields must stay do not keep another edited text from letting go of its own.
#[test]
fn a_chain_of_kept_fields_does_not_keep_the_others() {
    let mut d = Drawing::new_metric();
    d.layouts.push(Layout::new("S1", 10));
    let mut tops: Vec<Handle> = Vec::new();
    for k in 0..11 {
        let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 20.0 * f64::from(k)))).unwrap();
        let dict = field_objects(&mut d, h, CODE, "");
        Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
        // Each text but the first and the last also links the field of the one before it.
        if let Some(&before) = tops.last().filter(|_| k < 10) {
            d.modify_entity(h, |e| e.common.xdata = vec![tag(1001, "MYAPP"), tag(1005, &before.hex())]).unwrap();
        }
        let known: Vec<Handle> = tops.clone();
        let top = d
            .foreign
            .objects
            .iter()
            .find(|o| o.kind == "FIELD" && !known.contains(&o.handle) && o.tags.iter().any(|t| t.code == 1 && t.value == "_text"));
        tops.push(top.unwrap().handle);
    }
    // Something else holds the last field of the chain.
    held_by_a_record(&mut d, tops[9]);

    let mut back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let texts = texts_of(&back);
    for &h in &texts {
        edit(&mut back, h, "HELLO");
    }
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&back).as_bytes()).unwrap();
    let texts = texts_of(&again);
    assert!(shows_edit(&again, texts[10]), "the text nothing links lets go");
    assert!(texts.iter().take(10).all(|&h| shows_edit(&again, h)), "the linked fields are inactive");
    assert_eq!(fields_left(&again), 20);
    assert_eq!(dangling(&again), []);
}

/// The record a file kept for an attribute that is gone does not take over a shared field: it is
/// not written, so the field would be lost with it.
#[test]
fn the_record_of_a_gone_attribute_does_not_take_a_shared_field() {
    let (mut d, _, _) = one_field();
    d.blocks.insert("TB".into(), Arc::new(Block::new("TB")));
    let insert = Insert {
        block: "TB".into(),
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
    d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Insert(insert)).unwrap();
    d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 40.0))).unwrap();

    let mut back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let (a, b) = (texts_of(&back)[0], texts_of(&back)[1]);
    let held = back.foreign.entities.get(&a).and_then(|x| x.xdict).unwrap();
    let ih = back.layouts.iter().flat_map(|l| l.entities.iter()).find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
    // The stale record's dictionary comes first by handle.
    let stale = back.new_handle();
    let (_, fields) = name_the_same_fields(&mut back, b, held);
    let f = Arc::make_mut(&mut back.foreign);
    f.objects.push(ForeignObject {
        handle: stale,
        kind: "DICTIONARY".into(),
        tags: vec![tag(5, &stale.hex()), tag(330, &ih.hex()), tag(3, "ACAD_FIELD"), tag(350, &fields.hex())],
    });
    f.records.insert(cadcraft_doc::field::attrib_key(ih, "Gone", 0), ForeignExtra { xdict: Some(stale), ..ForeignExtra::default() });
    edit(&mut back, a, "HELLO");
    let saved = cadcraft_io::write_dxf(&back);
    let again = cadcraft_io::read_dxf(saved.as_bytes()).unwrap();
    let texts = texts_of(&again);
    assert!(shows_edit(&again, texts[0]));
    assert!(again.foreign.text_field(texts[1]).is_some(), "the other text keeps its field");
    assert_eq!(fields_written(&saved), 2);
    assert_eq!(dangling(&again), []);
}

/// A dictionary that the field's owner shares with other texts, and that holds more than the
/// field, is owned by one of those when the owner lets go, edited as they all are: a dictionary
/// that names an owner which no longer links it is not read back.
#[test]
fn a_shared_dictionary_keeps_its_other_entry_when_every_sharer_is_edited() {
    for sharers in [2, 3] {
        let (mut d, a, dict) = one_field();
        for k in 1..sharers {
            let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 20.0 + 20.0 * f64::from(k)))).unwrap();
            Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
        }
        let record = d.new_handle();
        object_mut(&mut d, dict).tags.extend([tag(3, "MYKEY"), tag(360, &record.hex())]);
        Arc::make_mut(&mut d.foreign).objects.push(ForeignObject {
            handle: record,
            kind: "XRECORD".into(),
            tags: vec![tag(5, &record.hex()), tag(330, &dict.hex()), tag(1, "mine")],
        });

        let mut back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
        let texts = texts_of(&back);
        assert_eq!(texts[0], a, "the owner is the first text");
        for &h in &texts {
            edit(&mut back, h, "HELLO");
        }
        let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&back).as_bytes()).unwrap();
        let texts = texts_of(&again);
        // Each sharer lets go of the link in turn; the last one has the dictionary left.
        let held = texts.last().and_then(|h| again.foreign.entities.get(h)).and_then(|x| x.xdict);
        let kept = held.and_then(|x| again.foreign.objects.iter().find(|o| o.handle == x));
        assert!(kept.is_some_and(|o| o.tags.iter().any(|t| t.code == 3 && t.value == "MYKEY")), "{sharers}: the dictionary is kept");
        assert!(again.foreign.objects.iter().any(|o| o.kind == "XRECORD"), "{sharers}: with its record");
        assert!(texts.iter().all(|&h| again.foreign.text_field(h).is_none()), "{sharers}");
        assert_eq!(fields_left(&again), 0, "{sharers}");
        assert_eq!(dangling(&again), [], "{sharers}");
    }
}

/// A save that drops the field of many texts sharing one dictionary looks through it, and for
/// its next owner, a number of times that does not grow with them.
#[test]
fn many_edited_sharers_of_a_dictionary_take_linear_work() {
    let work = |sharers: usize| {
        let (mut d, a, dict) = one_field();
        let mut texts = vec![a];
        for _ in 1..sharers {
            let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 20.0))).unwrap();
            Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
            texts.push(h);
        }
        // The dictionary is as long as its sharers are many.
        object_mut(&mut d, dict).tags.extend((0..sharers).flat_map(|i| [tag(3, &format!("KEY{i}")), tag(360, "0")]));
        let foreign = Arc::make_mut(&mut d.foreign);
        foreign.drop_fields(&texts, &[], [], None);
        assert_eq!(foreign.entities.values().filter(|x| x.xdict == Some(dict)).count(), 1, "{sharers}: one keeps it");
        foreign.object_index.save_work()
    };
    let (few, many) = (work(100), work(200));
    assert!(many <= 2 * few + 16, "twice the sharers, at most about twice the work: {few} {many}");
}

/// Every text that lets go of a shared dictionary stops being its reactor; the one left with it,
/// for its other entry, is its only one.
#[test]
fn only_the_text_left_with_a_shared_dictionary_stays_its_reactor() {
    let (mut d, a, dict) = one_field();
    let mut texts = vec![a];
    for k in 1..3 {
        let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 20.0 + 20.0 * f64::from(k)))).unwrap();
        Arc::make_mut(&mut d.foreign).entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
        texts.push(h);
    }
    let record = d.new_handle();
    let mut reactors = vec![tag(102, "{ACAD_REACTORS")];
    reactors.extend(texts.iter().map(|h| tag(330, &h.hex())));
    reactors.push(tag(102, "}"));
    let tags = &mut object_mut(&mut d, dict).tags;
    tags.splice(1..1, reactors);
    tags.extend([tag(3, "MYKEY"), tag(360, &record.hex())]);
    Arc::make_mut(&mut d.foreign).objects.push(ForeignObject {
        handle: record,
        kind: "XRECORD".into(),
        tags: vec![tag(5, &record.hex()), tag(330, &dict.hex()), tag(1, "mine")],
    });

    let mut back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    for h in texts_of(&back) {
        edit(&mut back, h, "HELLO");
    }
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&back).as_bytes()).unwrap();
    let last = *texts_of(&again).last().unwrap();
    let held = again.foreign.entities.get(&last).and_then(|x| x.xdict);
    let kept = held.and_then(|x| again.foreign.objects.iter().find(|o| o.handle == x)).expect("the dictionary is kept");
    let listed: Vec<&str> = kept.tags.iter().skip_while(|t| t.code != 102).skip(1).take_while(|t| t.code != 102).map(|t| t.value.as_str()).collect();
    assert_eq!(listed, [last.hex()]);
    assert_eq!(dangling(&again), []);
}

#[test]
fn distinct_dictionaries_sharing_one_field_take_linear_work() {
    let work = |n, ownerless| {
        let (mut d, a, dict) = one_field();
        let mut edited = vec![a];
        let mut reactors = vec![tag(102, "{ACAD_REACTORS"), tag(330, &dict.hex())];
        for _ in 0..n {
            let h = d.add(&Space::Paper("S1".into()), Common::default(), EntityKind::Text(text("MODEL", 20.0))).unwrap();
            let (other, _) = name_the_same_fields(&mut d, h, dict);
            reactors.push(tag(330, &other.hex()));
            edited.push(h);
        }
        let keeper = edited.pop().unwrap();
        let (last, fields) = (
            d.foreign.entities[&keeper].xdict.unwrap(),
            object_mut(&mut d, dict).tags.iter().find(|t| t.code == 350).and_then(|t| Handle::parse_hex(&t.value)).unwrap(),
        );
        if ownerless {
            for o in &mut Arc::make_mut(&mut d.foreign).objects {
                if o.handle == fields {
                    o.tags.retain(|t| t.code != 330);
                } else if o.kind == "DICTIONARY" {
                    o.tags.iter_mut().find(|t| t.code == 350).unwrap().code = 360;
                }
            }
        }
        reactors.push(tag(102, "}"));
        object_mut(&mut d, fields).tags.splice(1..1, reactors);
        let f = Arc::make_mut(&mut d.foreign);
        f.drop_fields(&edited, &[], [], None);
        assert!(f.text_field(keeper).is_some());
        let kept = f.objects.iter().find(|o| o.handle == fields).unwrap();
        assert_eq!(kept.tags.iter().filter(|t| t.code == 330).map(|t| t.value.clone()).collect::<Vec<_>>(), [last.hex(), last.hex()]);
        f.object_index.save_work()
    };
    for ownerless in [true, false] {
        let (few, many) = (work(100, ownerless), work(200, ownerless));
        assert!(many <= 2 * few + 16, "{few} {many}");
    }
}

#[test]
fn detaching_a_linked_field_preserves_other_dictionary_keys() {
    let (mut d, _, dict) = one_field();
    let top = top_of(&d);
    object_mut(&mut d, dict).tags.extend([tag(3, "cadcraft_detached_field_0"), tag(350, &top.hex())]);
    let (_, again, texts) = saved_after_an_edit(&d);
    assert!(shows_edit(&again, texts[0]));
    let xdict = again.foreign.entities[&texts[0]].xdict.unwrap();
    let root = again.foreign.objects.iter().find(|o| o.handle == xdict).unwrap();
    assert!(root.tags.iter().any(|t| t.code == 3 && t.value == "cadcraft_detached_field_0"));
    assert!(root.tags.iter().any(|t| t.code == 3 && t.value == "CADCRAFT_DETACHED_FIELD_1"));
    assert_eq!(dangling(&again), []);
}

#[test]
fn literals_longer_than_the_field_code_limit_still_protect_edits() {
    let long = "X".repeat(cadcraft_doc::field::MAX_CODE + 1);
    let (mut d, h) = loaded_text(CODE, &long);
    assert_eq!(d.foreign.text_field(h).unwrap().text_for("HELLO", "S1"), None);
    edit(&mut d, h, "HELLO");
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert!(shows_edit(&again, texts_of(&again)[0]));

    let (mut d, h, _) = attribute_sheet(0);
    let set = |d: &mut Drawing, h, value: &str| {
        d.modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs[0].text.value = value.into();
            }
        })
        .unwrap();
    };
    set(&mut d, h, &long);
    let file = owned_by_the_attribute(&cadcraft_io::write_dxf(&d));
    let mut loaded = cadcraft_io::read_dxf(file.as_bytes()).unwrap();
    let insert = |d: &Drawing| d.layouts.iter().flat_map(|l| l.entities.iter()).find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
    let ih = insert(&loaded);
    assert_eq!(loaded.foreign.attrib_field(ih, "Sheet", 0).unwrap().text_for("HELLO", "S1"), None);
    set(&mut loaded, ih, "HELLO");
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&loaded).as_bytes()).unwrap();
    assert!(again.foreign.attrib_field(insert(&again), "Sheet", 0).is_none());
    assert!(matches!(&again.entity(insert(&again)).unwrap().kind, EntityKind::Insert(i) if i.attribs[0].text.value == "HELLO"));
}
