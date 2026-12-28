//! WBLOCK gives the written objects new handles: associative dimensions and hatches follow the
//! written copies of their objects, and let go of objects that are not written (#4500). So do pasted
//! ones, in another drawing and in the same one.

use std::collections::BTreeSet;

use cadcraft_engine::Session;
use cadcraft_engine::assoc::def_point;
use cadcraft_engine::doc::{AssocSnap, Block, Dimension, Drawing, Entity, EntityKind, Handle, Hatch};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn session() -> Session {
    crate::refedit_xref::hooks();
    cadcraft_io::dwg_worker::allow_in_process();
    let mut s = Session::new();
    s.new_drawing(true);
    s
}

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Value {
    s.execute("line", &json!({ "points": [a, b] })).unwrap()["handles"][0].clone()
}

/// An aligned dimension between the far ends of two lines, and the lines: first, dimension, second.
fn dimensioned_lines(s: &mut Session) -> [Value; 3] {
    let first = line(s, [0.0, 0.0], [0.0, 5.0]);
    let second = line(s, [10.0, 0.0], [10.0, 20.0]);
    let dim = s.execute("dimaligned", &json!({ "p1": [0, 5], "p2": [10, 20], "at": [2, 18] })).unwrap()["handle"].clone();
    let h = Handle::parse_hex(dim.as_str().unwrap()).unwrap();
    let EntityKind::Dimension(dm) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("no dimension") };
    assert_eq!(dm.assoc.len(), 2, "both ends are attached");
    [first, dim, second]
}

/// The drawings that WBLOCK and -WBLOCK write with `params`, as DXF and as DWG.
fn written(s: &mut Session, params: &Value) -> Vec<(String, Drawing)> {
    let dir = TempDir::new("wblock-links");
    let mut out = Vec::new();
    // -WBLOCK last: it erases the objects it writes.
    for (cmd, ext) in [("wblock", "dxf"), ("wblock", "dwg"), ("-wblock", "dxf")] {
        let path = dir.path_str(&format!("part{cmd}.{ext}"));
        let mut p = params.clone();
        p["path"] = json!(path);
        s.execute(cmd, &p).unwrap();
        let d = cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap();
        out.push((format!("{cmd} {ext}"), d));
    }
    out
}

/// A line with another program's record in its extension dictionary, naming the line itself, a
/// second line and a third. The file's layer has the next free handle, `seed` if given, as in a file
/// that numbers its records above its seed. Synthetic.
fn with_kept_data(s: &mut Session, seed: Option<u64>) {
    let line = |h: &str, x: u8, xdict: &str| format!("0 LINE|5 {h}|{xdict}100 AcDbEntity|8 0|100 AcDbLine|10 0|20 0|30 0|11 {x}|21 0|31 0|");
    let file = [
        "0 SECTION|2 HEADER|9 $ACADVER|1 AC1032|0 ENDSEC|0 SECTION|2 ENTITIES|",
        &line("100", 1, "102 {ACAD_XDICTIONARY|360 201|102 }|"),
        &line("101", 2, ""),
        &line("102", 3, ""),
        "0 ENDSEC|0 SECTION|2 OBJECTS|0 DICTIONARY|5 200|330 0|100 AcDbDictionary|281 1|",
        "0 DICTIONARY|5 201|330 100|100 AcDbDictionary|280 1|281 1|3 INFO|360 202|3 AcDbBlockRepresentation|360 203|",
        "0 XRECORD|5 202|330 201|100 AcDbXrecord|280 1|1 KEEP_ME|340 100|340 101|340 102|",
        "0 XRECORD|5 203|330 201|100 AcDbXrecord|280 1|1 STATE|0 ENDSEC|0 EOF|",
    ]
    .concat();
    let dxf: String = file.split_terminator('|').map(|l| l.replacen(' ', "\n", 1) + "\n").collect();
    let mut d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    d.handseed = seed.unwrap_or(d.handseed);
    let (next, layer) = (Handle(d.handseed), ("LAYER".to_string(), "0".to_string()));
    let kept = std::sync::Arc::make_mut(&mut d.foreign);
    kept.targets.insert(next, layer);
    *s.doc_mut().unwrap() = d;
}

/// -WBLOCK erases the objects it writes, so what another program keeps with them went with it.
#[test]
fn written_objects_keep_the_data_of_other_programs() {
    let mut files = Vec::new();
    // Also past the top of the range of handles, where a damaged file can put the seed.
    for seed in [None, Some(cadcraft_doc::HANDLE_LIMIT + 1)] {
        let mut s = session();
        with_kept_data(&mut s, seed);
        files.extend(written(&mut s, &json!({ "handles": ["100", "101"] })));
    }
    for (from, d) in files {
        let length = |h| if let Some(EntityKind::Line(l)) = d.entity(h).map(|e| &e.kind) { Some((l.b - l.a).len().round()) } else { None };
        let owner = d.model.iter().find(|e| length(e.handle) == Some(1.0)).unwrap().handle;
        let object = |h: Handle| d.foreign.objects.iter().find(|o| o.handle == h);
        let root = d.foreign.entities.get(&owner).and_then(|x| x.xdict).unwrap_or_else(|| panic!("{from}: no dictionary"));
        let handles = |h: Handle, code: i32| {
            let tags = &object(h).unwrap_or_else(|| panic!("{from}: {h:?} is missing")).tags;
            tags.iter().filter(|t| t.code == code).filter_map(|t| Handle::parse_hex(&t.value)).collect::<Vec<_>>()
        };
        let entries = handles(root, 360);
        assert_eq!(entries.len(), 1, "{from}: the state of a dynamic block that is not written is left out");
        assert!(object(entries[0]).unwrap().tags.iter().any(|t| t.value == "KEEP_ME"), "{from}");
        let named: Vec<_> = handles(entries[0], 340).into_iter().filter_map(length).collect();
        assert_eq!(named, [1.0, 2.0], "{from}: the written lines, and nothing for the third");
    }
}

/// Xdata of a written object, and of an object in a block written with it, can name a layer. That of
/// the first can also name its own extension dictionary and a record there. All are in the file,
/// under other handles.
#[test]
fn links_in_xdata_to_a_layer_and_to_the_objects_own_records_are_kept() {
    let mut s = session();
    with_kept_data(&mut s, None);
    let doc = s.doc().unwrap();
    let layer = doc.foreign.targets.iter().find(|(_, k)| (k.0.as_str(), k.1.as_str()) == ("LAYER", "0")).unwrap().0.hex();
    // A layer of the file that nothing uses: WBLOCK leaves it out.
    s.execute("layer.new", &json!({ "name": "UNUSED", "current": false })).unwrap();
    // Nor are a group and an attribute of a reference that stays behind in the new file.
    let left = [(Handle(0x90), ("LAYER", "UNUSED")), (Handle(0x91), ("NOD/ACAD_GROUP", "PAIR")), (Handle(0x92), ("ATTRIB", "102/TAG/0"))];
    let kept = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    kept.targets.extend(left.map(|(h, (kind, name))| (h, (kind.into(), name.into()))));
    let part = line(&mut s, [0.0, 0.0], [4.0, 0.0]);
    s.execute("properties.set", &json!({ "handles": [part], "xdata": { "ACME": [[1005, layer]] } })).unwrap();
    s.execute("block", &json!({ "name": "PART", "base": [0, 0], "handles": [part] })).unwrap();
    let insert = s.execute("insert", &json!({ "name": "PART", "at": [0, 0] })).unwrap()["handle"].clone();
    // 203 is the state of a dynamic block, which stays behind, and 102 a line that is not written.
    let named = json!([[1005, layer], [1005, "201"], [1005, "202"], [1005, "203"], [1005, "102"], [1005, "90"], [1005, "91"], [1005, "92"]]);
    s.execute("properties.set", &json!({ "handles": ["100"], "xdata": { "ACME": named } })).unwrap();
    for (from, d) in written(&mut s, &json!({ "handles": ["100", insert] })) {
        let links = |e: &Entity| -> Vec<Handle> {
            e.common.xdata.iter().filter(|t| t.code == 1005).map(|t| Handle::parse_hex(&t.value).unwrap_or_default()).collect()
        };
        let is_layer = |h: Handle| d.foreign.targets.get(&h).is_some_and(|k| *k == ("LAYER".to_string(), "0".to_string()));
        let object = |h: Handle| d.foreign.objects.iter().find(|o| o.handle == h);
        assert!(d.layer("UNUSED").is_none(), "{from}: purged");
        let e = d.model.iter().find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap();
        let named = links(e);
        assert!(is_layer(named[0]), "{from}: the layer, {named:?}");
        assert_eq!(Some(named[1]), d.foreign.entities[&e.handle].xdict, "{from}: its dictionary");
        assert!(object(named[2]).is_some_and(|o| o.tags.iter().any(|t| t.value == "KEEP_ME")), "{from}: the record");
        assert_eq!(named[3..], [Handle(0); 5], "{from}: what is not written");
        let member = d.block("PART").unwrap().entities.iter().next().unwrap();
        assert!(is_layer(links(member)[0]), "{from}: the layer, from the block");
    }
}

fn dimension(d: &Drawing) -> &Dimension {
    d.model.iter().find_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm) } else { None }).unwrap()
}

fn hatch(d: &Drawing) -> &Hatch {
    d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap()
}

/// Every attached point of the dimension lies on an end of the line it names.
fn assert_attached(d: &Drawing, points: &[&str], from: &str) {
    let dm = dimension(d);
    let names: Vec<&str> = dm.assoc.iter().map(|a| a.point.as_str()).collect();
    assert_eq!(names, points, "{from}: the attached points");
    for a in &dm.assoc {
        let Some(EntityKind::Line(l)) = d.entity(a.handle).map(|e| &e.kind) else { panic!("{from}: {} names no line", a.point) };
        let p = def_point(dm, &a.point).unwrap().xy();
        assert!(p.dist(l.a.xy()).min(p.dist(l.b.xy())) < 1e-6, "{from}: {} is on another line", a.point);
    }
}

#[test]
fn a_dimension_follows_the_written_lines() {
    let mut s = session();
    let [first, dim, second] = dimensioned_lines(&mut s);
    // The second line comes after the dimension that names it.
    for (from, d) in written(&mut s, &json!({ "handles": [first, dim, second], "base": [3, 4] })) {
        assert_attached(&d, &["p13", "p14"], &from);
    }
}

#[test]
fn a_dimension_in_a_block_written_by_name_follows_its_lines() {
    let mut s = session();
    let [first, dim, second] = dimensioned_lines(&mut s);
    // A definition whose links name its own objects, as one read from a file.
    let doc = s.doc_mut().unwrap();
    let mut part = Block::new("PART");
    for h in [first, dim, second] {
        let h = Handle::parse_hex(h.as_str().unwrap()).unwrap();
        part.entities.push((**doc.entity(h).unwrap()).clone());
        doc.remove_entity(h);
    }
    doc.blocks.insert("PART".into(), std::sync::Arc::new(part));
    for (from, d) in written(&mut s, &json!({ "name": "PART" })) {
        assert_attached(&d, &["p13", "p14"], &from);
    }
}

#[test]
fn a_dimension_lets_go_of_a_line_that_is_not_written() {
    let mut s = session();
    let [first, dim, second] = dimensioned_lines(&mut s);
    // More objects than the drawing had handles, so the old handle of the second line is one of theirs.
    let last = u64::from_str_radix(second.as_str().unwrap(), 16).unwrap();
    let mut handles = vec![first, dim];
    handles.extend((0..=last).map(|i| line(&mut s, [100.0 + i as f64, 0.0], [100.0 + i as f64, 1.0])));
    for (from, d) in written(&mut s, &json!({ "handles": handles })) {
        assert_attached(&d, &["p13"], &from);
    }
}

#[test]
fn a_hatch_follows_the_written_boundary_or_is_unlinked() {
    for missing in [false, true] {
        let mut s = session();
        let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]];
        let mut sides: Vec<Value> = corners.windows(2).map(|c| line(&mut s, c[0], c[1])).collect();
        let h = s.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap()["handle"].clone();
        if missing {
            sides.pop();
        }
        // The hatch first: its boundary comes after it.
        let handles: Vec<Value> = std::iter::once(h).chain(sides).collect();
        for (from, d) in written(&mut s, &json!({ "handles": handles })) {
            let h = hatch(&d);
            let sources: Vec<Handle> = h.loops.iter().flat_map(|l| l.sources.iter().copied()).collect();
            assert_eq!(h.associative, !missing, "{from}");
            assert_eq!(sources.len(), if missing { 0 } else { 4 }, "{from}: its boundary objects");
            assert!(sources.iter().all(|x| d.entity(*x).is_some_and(|e| matches!(e.kind, EntityKind::Line(_)))), "{from}");
        }
    }
}

/// A handle in xdata (group 1005) names the written copy; saved as 0, the link was lost, and
/// -WBLOCK erases the original.
#[test]
fn a_link_in_xdata_follows_the_written_line() {
    let mut s = session();
    // The written copies get other handles than these.
    line(&mut s, [0.0, 0.0], [9.0, 0.0]);
    let [first, second, third] = [1.0, 2.0, 3.0].map(|length| line(&mut s, [0.0, 0.0], [length, 0.0]));
    s.execute("properties.set", &json!({ "handles": [first], "xdata": { "ACME": [[1005, second], [1005, third]] } })).unwrap();
    for (from, d) in written(&mut s, &json!({ "handles": [first, second] })) {
        let length = |h| if let Some(EntityKind::Line(l)) = d.entity(h).map(|e| &e.kind) { Some((l.b - l.a).len().round()) } else { None };
        let linked = d.model.iter().find(|e| length(e.handle) == Some(1.0)).unwrap();
        let named = linked.common.xdata.iter().filter(|t| t.code == 1005).map(|t| length(Handle::parse_hex(&t.value).unwrap()));
        assert_eq!(named.collect::<Vec<_>>(), [Some(2.0), None], "{from}");
    }
}

/// A square of four lines and an associative hatch in it: the hatch, then the lines.
fn hatched_square(s: &mut Session) -> Vec<Value> {
    let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]];
    let sides: Vec<Value> = corners.windows(2).map(|c| line(s, c[0], c[1])).collect();
    let h = s.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap()["handle"].clone();
    std::iter::once(h).chain(sides).collect()
}

/// A drawing with only the objects `cmd` pastes of `handles`, after `others` lines were drawn in it.
/// They come from `s` over the clipboard, or with `text` as the text for another program.
fn pasted(s: &mut Session, handles: &[Value], cmd: &str, others: usize, text: bool) -> Drawing {
    s.execute("copyclip", &json!({ "handles": handles })).unwrap();
    if text {
        let t = cadcraft_engine::cmd::clipboard::system_text(s).unwrap();
        assert!(cadcraft_engine::cmd::clipboard::load_system_text(s, &t));
    }
    let from = s.active;
    s.new_drawing(true);
    let own: Vec<Value> = (0..others).map(|i| line(s, [i as f64, -50.0], [i as f64, -40.0])).collect();
    s.execute(cmd, &json!({})).unwrap();
    if !own.is_empty() {
        s.execute("erase", &json!({ "handles": own })).unwrap();
    }
    let mut d = s.doc().unwrap().clone();
    s.active = from;
    if cmd == "pasteblock" {
        let b = d.blocks.values().find(|b| b.name.starts_with("A$C")).unwrap().clone();
        d.model = b.entities.clone();
    }
    d
}

#[test]
fn pasted_dimensions_and_hatches_follow_the_pasted_objects() {
    for (cmd, others, text) in [("pasteorig", 0, false), ("pasteorig", 30, false), ("pasteblock", 30, false), ("pasteorig", 30, true)] {
        let from = format!("{cmd}, {others} lines there before, text {text}");
        let mut s = session();
        let objects = dimensioned_lines(&mut s);
        assert_attached(&pasted(&mut s, &objects, cmd, others, text), &["p13", "p14"], &from);
        // Without the second line only the end on the first stays attached.
        assert_attached(&pasted(&mut s, &objects[..2], cmd, others, text), &["p13"], &from);

        let mut s = session();
        let objects = hatched_square(&mut s);
        for missing in [false, true] {
            let d = pasted(&mut s, &objects[..objects.len() - usize::from(missing)], cmd, others, text);
            let sources: Vec<Handle> = hatch(&d).loops.iter().flat_map(|l| l.sources.iter().copied()).collect();
            assert_eq!(hatch(&d).associative, !missing, "{from}");
            assert_eq!(sources.len(), if missing { 0 } else { 4 }, "{from}: its boundary objects");
            assert!(sources.iter().all(|x| d.entity(*x).is_some_and(|e| matches!(e.kind, EntityKind::Line(_)))), "{from}");
        }
    }
}

/// The width of the hatch `h` in the active drawing.
fn extent(s: &Session, h: &Value) -> f64 {
    let h = Handle::parse_hex(h.as_str().unwrap()).unwrap();
    let EntityKind::Hatch(h) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("no hatch") };
    let xs = || h.loops.iter().flat_map(|l| &l.vertices).map(|v| v.p.x);
    xs().fold(f64::MIN, f64::max) - xs().fold(f64::MAX, f64::min)
}

#[test]
fn a_hatch_pasted_beside_the_original_follows_its_own_boundary() {
    let mut s = session();
    let objects = hatched_square(&mut s);
    s.execute("copyclip", &json!({ "handles": objects })).unwrap();
    let new = s.execute("pasteclip", &json!({ "at": [100, 0] })).unwrap()["handles"].as_array().unwrap().clone();
    let before = extent(&s, &new[0]);
    // The right side of the pasted square is moved outwards.
    s.execute("stretch", &json!({ "window": [[105, -5], [115, 15]], "delta": [5, 0] })).unwrap();
    assert!(extent(&s, &new[0]) > before + 1.0, "the pasted hatch fills the wider square");
    assert!((extent(&s, &objects[0]) - before).abs() < 1e-6, "the original stays");
}

#[test]
fn a_hatch_pasted_alone_in_place_still_follows_its_boundary() {
    for cmd in ["cutbase", "copybase"] {
        for (at, follows) in [([0, 0], true), ([100, 0], false)] {
            let mut s = session();
            let objects = hatched_square(&mut s);
            s.execute(cmd, &json!({ "handles": [objects[0]], "base": [0, 0] })).unwrap();
            let new = s.execute("pasteclip", &json!({ "at": at })).unwrap()["handles"][0].clone();
            let before = extent(&s, &new);
            s.execute("scale", &json!({ "handles": objects[1..], "base": [0, 0], "factor": 2 })).unwrap();
            assert_eq!(extent(&s, &new) > before + 1.0, follows, "{cmd}, pasted at {at:?}");
        }
    }
}

#[test]
fn links_inside_a_pasted_block_follow_the_objects_of_its_copy() {
    let mut s = session();
    let square = hatched_square(&mut s);
    let [first, dim, second] = dimensioned_lines(&mut s);
    let other = Handle::parse_hex(second.as_str().unwrap()).unwrap();
    let doc = s.doc_mut().unwrap();
    let mut part = Block::new("PART");
    for h in square.into_iter().chain([first, dim, second]) {
        let h = Handle::parse_hex(h.as_str().unwrap()).unwrap();
        let mut e = (**doc.entity(h).unwrap()).clone();
        // One point is attached where its line meets the other.
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.assoc[0].snap = AssocSnap::Intersection { other };
        }
        part.entities.push(e);
        doc.remove_entity(h);
    }
    doc.blocks.insert("PART".into(), std::sync::Arc::new(part));
    let insert = s.execute("insert", &json!({ "name": "PART", "at": [0, 0] })).unwrap()["handle"].clone();
    let mut d = pasted(&mut s, &[insert], "pasteorig", 30, false);
    d.model = d.block("PART").unwrap().entities.clone();
    // The block holds six lines, so a link must name its own: only the sides of the square are 10 long.
    let is_side = |h: &Handle| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Line(l)) if (l.a.xy().dist(l.b.xy()) - 10.0).abs() < 1e-6);
    let sources: BTreeSet<Handle> = hatch(&d).loops.iter().flat_map(|l| l.sources.iter().copied()).collect();
    assert!(hatch(&d).associative && sources.len() == 4 && sources.iter().all(is_side), "the hatch");
    assert_attached(&d, &["p13", "p14"], "in a pasted block");
    // The other line of the intersection is the second one, which the second point is attached to.
    let assoc = &dimension(&d).assoc;
    assert!(matches!(assoc[0].snap, AssocSnap::Intersection { other } if other == assoc[1].handle), "the other line");
}
