//! A justified TEXT opened from a file and edited by a command is saved with the baseline start
//! (DXF group 10) of what it now shows, not the one it was read with (#3729).
use cadcraft_doc::{Drawing, EntityKind, HAlign, Handle, Text};
use cadcraft_engine::Session;
use cadcraft_geom::Vec3;
use serde_json::{Value, json};

const BEFORE: &str = "ABCDEFGHIJ";

/// One text per justification, made, saved and opened again: each then has a stored group 10.
fn opened(justify: &[&str]) -> (Session, Vec<Handle>) {
    let mut s = Session::new();
    for (i, j) in justify.iter().enumerate() {
        s.execute("text", &json!({ "at": [100, 20 * i], "text": BEFORE, "height": 5, "justify": j })).unwrap();
    }
    let read = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    let mut s = Session::empty();
    s.open_drawing(read, "Opened", None);
    let handles = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    (s, handles)
}

fn text_of(d: &Drawing, h: Handle) -> Text {
    let EntityKind::Text(t) = &d.entity(h).unwrap().kind else { panic!("text") };
    t.clone()
}

/// Whether text `t`, placed baseline-left at `start`, covers what is drawn for it.
fn starts_at(d: &Drawing, t: &Text, start: Vec3) -> bool {
    let (_, want) = cadcraft_render::place_text_entity(d, t, &t.value);
    let left = Text { insert: start, align_pt: None, halign: HAlign::Left, valign: cadcraft_doc::VAlign::Baseline, ..t.clone() };
    let (_, got) = cadcraft_render::place_text_entity(d, &left, &left.value);
    let near = |a: cadcraft_geom::Vec2, b: cadcraft_geom::Vec2| a.dist(b) < 1e-6;
    near(got.min, want.min) && near(got.max, want.max)
}

#[test]
fn commands_that_change_a_justified_text_refresh_its_saved_insertion_point() {
    cadcraft_io::dwg_worker::allow_in_process();
    let edits: [(&str, Value); 4] = [
        ("textedit", json!({ "text": "ABCDEFGHIJK" })),
        ("properties.set", json!({ "text": "ABCDEFGHIJK" })),
        ("properties.set", json!({ "height": 5.5 })),
        ("properties.set", json!({ "widthFactor": 1.1 })),
    ];
    for (cmd, params) in edits {
        let (mut s, handles) = opened(&["C", "M", "R", "MC"]);
        let before: Vec<Text> = handles.iter().map(|h| text_of(s.doc().unwrap(), *h)).collect();
        for h in &handles {
            let mut p = params.clone();
            p[if cmd == "textedit" { "handle" } else { "handles" }] = if cmd == "textedit" { json!(h.hex()) } else { json!([h.hex()]) };
            s.execute(cmd, &p).unwrap();
        }
        for name in ["edited.dxf", "edited.dwg"] {
            let back = cadcraft_io::read(&cadcraft_io::write(s.doc().unwrap(), name).unwrap(), name).unwrap();
            for (h, old) in handles.iter().zip(&before) {
                let now = text_of(s.doc().unwrap(), *h);
                let saved = text_of(&back, *h);
                assert!(starts_at(s.doc().unwrap(), &now, saved.insert), "{cmd} {params} {name} {:?}: group 10 {:?}", now.halign, saved.insert);
                assert!(saved.insert.xy().dist(old.insert.xy()) > 1e-3, "{cmd} {params} {name} {:?}: group 10 stale", now.halign);
                assert_eq!(saved.align_pt.map(|a| a.xy()), old.align_pt.map(|a| a.xy()), "{cmd} {name}: group 11 moved");
            }
        }
    }
}

/// `properties.set` counts as changed only the objects that took one of its keys: `insert`, which
/// no object takes, comes back ignored and changes no text (#3729).
#[test]
fn properties_set_counts_only_objects_it_changed() {
    let (mut s, handles) = opened(&["C", "M"]);
    let before: Vec<Text> = handles.iter().map(|h| text_of(s.doc().unwrap(), *h)).collect();
    let all: Vec<String> = handles.iter().map(|h| h.hex()).collect();
    let r = s.execute("properties.set", &json!({ "handles": all, "insert": [0, 0] })).unwrap();
    assert_eq!(r["ignored"], json!(["insert"]), "{r}");
    assert_eq!(r["changed"], 0, "{r}");
    let after: Vec<Text> = handles.iter().map(|h| text_of(s.doc().unwrap(), *h)).collect();
    assert_eq!(after, before);
    // With a line among them, a key only the texts take counts the texts alone.
    let line = s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let mut some = all.clone();
    some.push(line["handle"].as_str().or_else(|| line["handles"][0].as_str()).unwrap().to_string());
    let r = s.execute("properties.set", &json!({ "handles": some, "height": 6 })).unwrap();
    assert_eq!(r["changed"].as_u64(), Some(handles.len() as u64), "{r}");
    // A value that is no point changes nothing either.
    let r = s.execute("properties.set", &json!({ "handles": [some.last().unwrap()], "start": [1] })).unwrap();
    assert_eq!((&r["changed"], &r["ignored"]), (&json!(0), &json!(["start"])), "{r}");
}

/// A copy of a justified text read from a file, by COPY or through the clipboard, is saved with
/// the baseline start of what it shows once its string changes. Its stored point lies a little
/// off CADCraft's own, as one from a program with another font does, and a letter more moves the
/// start by less than that may be off (#3729).
#[test]
fn an_edited_copy_of_a_text_from_a_file_refreshes_its_saved_insertion_point() {
    // A centred text, saved with a baseline start a little right of CADCraft's own, and opened.
    let (s, handles) = opened(&["C"]);
    let mut d = s.doc().unwrap().clone();
    d.modify_entity(handles[0], |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            t.insert.x += 0.3;
        }
    })
    .unwrap();
    std::sync::Arc::make_mut(&mut d.foreign).text_fits.clear();
    let read = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let original = text_of(&read, handles[0]);
    assert!(!starts_at(&read, &original, original.insert), "the stored point is not CADCraft's own");
    let copies: [&[(&str, Value)]; 2] =
        [&[("copy", json!({ "delta": [0, 50] }))], &[("copyclip", json!({})), ("pasteclip", json!({ "at": [0, 50] }))]];
    for steps in copies {
        let mut s = Session::empty();
        s.open_drawing(read.clone(), "Opened", None);
        let mut r = Value::Null;
        for (cmd, params) in steps {
            let mut p = params.clone();
            p["handles"] = json!([handles[0].hex()]);
            r = s.execute(cmd, &p).unwrap();
        }
        let copy = Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
        s.execute("textedit", &json!({ "handle": copy.hex(), "text": format!("{BEFORE}K") })).unwrap();
        let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
        let now = text_of(s.doc().unwrap(), copy);
        let saved = text_of(&back, copy);
        assert!(starts_at(s.doc().unwrap(), &now, saved.insert), "{steps:?}: group 10 {:?} is not where the baseline starts", saved.insert);
        // The original, untouched, keeps the point it was read with.
        assert_eq!(text_of(&back, handles[0]).insert, original.insert, "{steps:?}");
    }
}

/// The clipboard takes the read-time records with the objects, so a paste does not depend on what
/// their handles name where it lands: in another drawing the same handle can be another text.
#[test]
fn a_pasted_copy_is_judged_by_the_records_it_was_copied_with() {
    // Two drawings read from files, with one handle for a centred text in both: the first has it
    // with a baseline start a little right of CADCraft's own, the second with another string.
    let (s, handles) = opened(&["C"]);
    let h = handles[0];
    let read_with = |change: fn(&mut Text)| {
        let mut d = s.doc().unwrap().clone();
        d.modify_entity(h, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                change(t);
            }
        })
        .unwrap();
        std::sync::Arc::make_mut(&mut d.foreign).text_fits.clear();
        cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap()
    };
    let source = read_with(|t| t.insert.x += 0.3);
    let other = read_with(|t| t.value = "OTHER".into());
    assert_eq!(text_of(&other, h).value, "OTHER", "the test needs the handle to name another text there");
    let offset = |t: &Text| t.insert.xy() - t.align_pt.unwrap().xy();
    let stored = offset(&text_of(&source, h));
    // The height last used with the style there (group 42) says nothing about its texts.
    for last_height in [0.2, 3.7] {
        let (source, mut other) = (source.clone(), other.clone());
        other.text_styles.iter_mut().for_each(|s| s.last_height = last_height);
        let mut s = Session::empty();
        s.open_drawing(source, "Source", None);
        s.execute("copyclip", &json!({ "handles": [h.hex()] })).unwrap();
        s.open_drawing(other, "Other", None);
        let made = |r: Value| Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
        let pasted = made(s.execute("pasteclip", &json!({ "at": [0, 80] })).unwrap());
        let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
        assert!(offset(&text_of(&back, pasted)).dist(stored) < 1e-9, "an untouched paste keeps the start it was read with");
        // An edited paste gets the start of what it now shows.
        let pasted = made(s.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap());
        s.execute("textedit", &json!({ "handle": pasted.hex(), "text": format!("{BEFORE}K") })).unwrap();
        let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
        let now = text_of(s.doc().unwrap(), pasted);
        assert!(starts_at(s.doc().unwrap(), &now, text_of(&back, pasted).insert), "an edited paste into another drawing");
    }
}

/// The only text of block `name`.
fn block_text(d: &Drawing, name: &str) -> Text {
    let texts: Vec<_> =
        d.blocks.get(name).unwrap().entities.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.clone()) } else { None }).collect();
    assert_eq!(texts.len(), 1, "one text in {name}");
    texts[0].clone()
}

/// Change the only text of block `name`.
fn edit_block_text(d: &mut Drawing, name: &str, f: impl FnOnce(&mut Text)) {
    let b = std::sync::Arc::make_mut(d.blocks.get_mut(name).unwrap());
    let h = b.entities.iter().find(|e| matches!(e.kind, EntityKind::Text(_))).unwrap().handle;
    b.entities.modify(h, |e| {
        if let EntityKind::Text(t) = &mut e.kind {
            f(t);
        }
    });
}

/// A block that a paste brings into another drawing keeps the read-time records of its texts:
/// one of them that is changed there is saved with the start of what it now shows.
#[test]
fn a_text_in_a_block_pasted_into_another_drawing_is_judged_by_its_record() {
    // A block with a centred text and a reference to it, read with the text's baseline start a
    // little right of CADCraft's own.
    let (mut s, handles) = opened(&["C"]);
    s.execute("block", &json!({ "name": "TB", "base": [0, 0], "handles": [handles[0].hex()], "keep": "delete" })).unwrap();
    s.execute("insert", &json!({ "name": "TB", "at": [0, 0] })).unwrap();
    let mut d = s.doc().unwrap().clone();
    edit_block_text(&mut d, "TB", |t| t.insert.x += 0.3);
    std::sync::Arc::make_mut(&mut d.foreign).text_fits.clear();
    let read = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let original = block_text(&read, "TB");
    assert!(!starts_at(&read, &original, original.insert), "the stored point is not CADCraft's own");
    let reference = read.model.iter().next().unwrap().handle;
    let mut s = Session::empty();
    s.open_drawing(read, "Opened", None);
    s.execute("copyclip", &json!({ "handles": [reference.hex()] })).unwrap();
    s.open_drawing(Drawing::new_metric(), "Other", None);
    s.execute("pasteclip", &json!({ "at": [0, 0] })).unwrap();
    // Untouched, the text of the pasted block keeps the start it was read with.
    let pasted = s.doc().unwrap().clone();
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&pasted).as_bytes()).unwrap();
    assert!(block_text(&back, "TB").insert.xy().dist(original.insert.xy()) < 1e-9, "an untouched block text");
    // With another letter it gets the start of what it now shows.
    let mut edited = pasted;
    edit_block_text(&mut edited, "TB", |t| t.value = format!("{BEFORE}K"));
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&edited).as_bytes()).unwrap();
    let now = block_text(&edited, "TB");
    assert!(starts_at(&edited, &now, block_text(&back, "TB").insert), "an edited block text");
}
