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
