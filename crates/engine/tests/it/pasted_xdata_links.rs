//! The handles in xdata (group 1005) of objects pasted into another drawing name the pasted copies.
//! Left as they were, they named whatever object got that number there.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, Entity, EntityKind, EntityStore, Handle, xdata_of};
use serde_json::{Value, json};

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn line(s: &mut Session, length: f64) -> Value {
    run(s, "line", json!({ "points": [[0, 0], [length, 0]] }))["handles"][0].clone()
}

/// Three lines, 1, 2 and 3 long; the first names the other two. Its handles are those a new drawing
/// gives a few objects later.
fn linked() -> (Session, [Value; 3]) {
    crate::refedit_xref::hooks();
    let mut s = Session::new();
    s.new_drawing(true);
    let lines = [1.0, 2.0, 3.0].map(|length| line(&mut s, length));
    run(&mut s, "properties.set", json!({ "handles": [lines[0]], "xdata": { "ACME": [[1005, lines[1]], [1005, lines[2]]] } }));
    (s, lines)
}

fn length(e: &Entity) -> f64 {
    if let EntityKind::Line(l) = &e.kind { (l.b - l.a).len().round() } else { f64::NAN }
}

/// The lengths of the lines of `d` that the last 1-long line of `store` names; `None` for 0.
fn named(d: &Drawing, store: &EntityStore) -> Vec<Option<f64>> {
    let first = store.iter().filter(|e| length(e) == 1.0).last().unwrap();
    let handles = xdata_of(&first.common.xdata, "ACME").unwrap().iter().filter(|t| t.code == 1005).map(|t| Handle::parse_hex(&t.value).unwrap());
    let find = |h| d.entity(h).or_else(|| store.get(h)).unwrap_or_else(|| panic!("{h:?} names nothing"));
    handles.map(|h| (h.0 != 0).then(|| length(find(h)))).collect()
}

fn add_lines(s: &mut Session) {
    for _ in 0..20 {
        line(s, 9.0);
    }
}

#[test]
fn a_link_follows_the_paste_into_another_drawing() {
    let (mut s, [first, second, _]) = linked();
    run(&mut s, "copyclip", json!({ "handles": [first, second] }));
    // The third line is not on the clipboard: nothing is named for it.
    let expected = [Some(2.0), None];
    for paste in ["pasteclip", "pasteblock"] {
        s.new_drawing(true);
        line(&mut s, 8.0);
        run(&mut s, paste, json!({ "at": [0, 0] }));
        add_lines(&mut s);
        let d = s.doc().unwrap();
        let block = d.blocks.values().find(|b| b.name.starts_with("A$C"));
        assert_eq!(named(d, block.map_or(&d.model, |b| &b.entities)), expected, "{paste}");
    }
    // By way of the system clipboard, as another window gets them.
    let text = cadcraft_engine::cmd::clipboard::system_text(&s).unwrap();
    assert!(cadcraft_engine::cmd::clipboard::load_system_text(&mut s, &text));
    s.new_drawing(true);
    line(&mut s, 8.0);
    run(&mut s, "pasteclip", json!({ "at": [0, 0] }));
    add_lines(&mut s);
    let d = s.doc().unwrap();
    assert_eq!(named(d, &d.model), expected, "the system clipboard");
}

#[test]
fn a_link_in_a_pasted_block_follows_it() {
    let (mut s, lines) = linked();
    run(&mut s, "block", json!({ "name": "PART", "base": [0, 0], "handles": lines, "keep": "delete" }));
    let doc = s.doc_mut().unwrap();
    let part = std::sync::Arc::make_mut(doc.blocks.get_mut("PART").unwrap());
    let handles: Vec<Handle> = part.entities.iter().map(|e| e.handle).collect();
    part.entities.modify(handles[0], |e| {
        for (t, h) in e.common.xdata.iter_mut().filter(|t| t.code == 1005).zip(&handles[1..]) {
            t.value = h.hex();
        }
    });
    let insert = run(&mut s, "insert", json!({ "name": "PART", "at": [0, 0] }))["handle"].clone();
    run(&mut s, "copyclip", json!({ "handles": [insert] }));
    s.new_drawing(true);
    line(&mut s, 8.0);
    run(&mut s, "pasteclip", json!({ "at": [0, 0] }));
    add_lines(&mut s);
    let d = s.doc().unwrap();
    assert_eq!(named(d, &d.block("PART").unwrap().entities), [Some(2.0), Some(3.0)]);
}

/// A drawing with the block PART of a 1-long line that names a line beside its reference, which
/// names it. The reference and the line beside it.
fn linked_across() -> (Session, [Value; 2]) {
    let (mut s, [first, second, _]) = linked();
    run(&mut s, "block", json!({ "name": "PART", "base": [0, 0], "handles": [first], "keep": "delete" }));
    let insert = run(&mut s, "insert", json!({ "name": "PART", "at": [0, 0] }))["handle"].clone();
    let doc = s.doc_mut().unwrap();
    let part = std::sync::Arc::make_mut(doc.blocks.get_mut("PART").unwrap());
    let member = part.entities.iter().next().unwrap().handle;
    part.entities.modify(member, |e| e.common.xdata.iter_mut().find(|t| t.code == 1005).unwrap().value = second.as_str().unwrap().into());
    run(&mut s, "properties.set", json!({ "handles": [second], "xdata": { "ACME": [[1005, member.hex()]] } }));
    (s, [insert, second])
}

/// Both links between an object and a member of a block, once both were copied.
fn assert_linked_across(d: &Drawing, what: &str) {
    let member = d.block("PART").unwrap().entities.iter().next().unwrap();
    let store = d.blocks.values().find(|b| b.name.starts_with("A$C")).map_or(&d.model, |b| &b.entities);
    let beside = store.iter().filter(|e| length(e) == 2.0).last().unwrap();
    let names = |e: &Entity| Handle::parse_hex(&e.common.xdata.iter().find(|t| t.code == 1005).unwrap().value).unwrap();
    assert_eq!([names(member), names(beside)], [beside.handle, member.handle], "{what}");
}

#[test]
fn links_between_an_object_and_a_block_s_follow_both() {
    let (mut s, handles) = linked_across();
    run(&mut s, "copyclip", json!({ "handles": handles }));
    let text = cadcraft_engine::cmd::clipboard::system_text(&s).unwrap();
    for what in ["the clipboard", "the system clipboard"] {
        for paste in ["pasteclip", "pasteblock"] {
            s.new_drawing(true);
            line(&mut s, 8.0);
            run(&mut s, paste, json!({ "at": [0, 0] }));
            assert_linked_across(s.doc().unwrap(), &format!("{what}, {paste}"));
        }
        assert!(cadcraft_engine::cmd::clipboard::load_system_text(&mut s, &text));
    }

    let (mut s, handles) = linked_across();
    let dir = crate::temp_dir::TempDir::new("wblock-across");
    let path = dir.path_str("part.dxf");
    run(&mut s, "wblock", json!({ "handles": handles, "path": path }));
    assert_linked_across(&cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap(), "wblock");
}

/// The written block is also kept as a block, an arrowhead of the current dimension style: the
/// objects of each name those they are with.
#[test]
fn links_in_a_block_written_by_name_follow_beside_the_block_itself() {
    let (mut s, [first, second, _]) = linked();
    run(&mut s, "block", json!({ "name": "PART", "base": [0, 0], "handles": [first, second], "keep": "delete" }));
    let doc = s.doc_mut().unwrap();
    let part = std::sync::Arc::make_mut(doc.blocks.get_mut("PART").unwrap());
    let handles: Vec<Handle> = part.entities.iter().map(|e| e.handle).collect();
    part.entities.modify(handles[0], |e| e.common.xdata.iter_mut().find(|t| t.code == 1005).unwrap().value = handles[1].hex());
    run(&mut s, "dimstyle", json!({ "name": "Standard", "DIMBLK": "PART" }));
    let dir = crate::temp_dir::TempDir::new("wblock-arrow");
    let path = dir.path_str("part.dxf");
    run(&mut s, "wblock", json!({ "name": "PART", "path": path }));
    let d = cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap();
    for store in [&d.model, &d.block("PART").expect("the arrowhead").entities] {
        let first = store.iter().find(|e| length(e) == 1.0).unwrap();
        let links: Vec<_> = first.common.xdata.iter().filter(|t| t.code == 1005).map(|t| Handle::parse_hex(&t.value).unwrap()).collect();
        assert_eq!(links, [store.iter().find(|e| length(e) == 2.0).unwrap().handle, Handle(0)]);
    }
}

/// A paste into the drawing itself copies an array's block: links between its objects and those
/// outside it stay, whether or not the paste has these too.
#[test]
fn links_of_an_array_pasted_beside_it_stay() {
    let (mut s, [first, second, third]) = linked();
    run(&mut s, "arrayrect", json!({ "handles": [first], "columns": 2, "rows": 1, "column_spacing": 50, "associative": true }));
    let d = s.doc().unwrap();
    let array = d.model.iter().last().unwrap().handle;
    let member = d.blocks.values().flat_map(|b| b.entities.iter()).find(|e| length(e) == 1.0).unwrap().handle;
    run(&mut s, "properties.set", json!({ "handles": [second], "xdata": { "ACME": [[1005, member.hex()]] } }));
    let links = |e: &Entity| e.common.xdata.iter().filter(|t| t.code == 1005).map(|t| json!(t.value)).collect::<Vec<_>>();
    for (pasted, handles) in [(2, json!([array.hex()])), (3, json!([array.hex(), second]))] {
        run(&mut s, "copyclip", json!({ "handles": handles }));
        run(&mut s, "pasteclip", json!({ "at": [0, 30] }));
        let d = s.doc().unwrap();
        let members: Vec<_> = d.blocks.values().flat_map(|b| b.entities.iter()).filter(|e| length(e) == 1.0).collect();
        assert_eq!(members.len(), pasted, "each paste has a block of its own");
        for e in members {
            assert_eq!(links(e), [second.clone(), third.clone()]);
        }
        for e in d.model.iter().filter(|e| length(e) == 2.0) {
            assert_eq!(links(e), [json!(member.hex())]);
        }
    }
}

/// In the drawing itself a copy names what its original does, until that is gone.
#[test]
fn a_link_stays_in_its_own_drawing() {
    let (mut s, [first, second, third]) = linked();
    run(&mut s, "copyclip", json!({ "handles": [first, second] }));
    run(&mut s, "pasteclip", json!({ "at": [0, 0] }));
    let names = |s: &Session| {
        let last = s.doc().unwrap().model.iter().filter(|e| length(e) == 1.0).last().unwrap();
        last.common.xdata.iter().filter(|t| t.code == 1005).map(|t| json!(t.value)).collect::<Vec<_>>()
    };
    assert_eq!(names(&s), [second.clone(), third.clone()]);

    run(&mut s, "cutclip", json!({ "handles": [first, second] }));
    run(&mut s, "pasteclip", json!({ "at": [0, 0] }));
    let d = s.doc().unwrap();
    assert_eq!(named(d, &d.model), [Some(2.0), Some(3.0)]);
    assert_eq!(names(&s)[1], third);
}
