//! Objects that are copied, pasted or put into a block lie on each other as the originals do, in
//! whatever order they were selected (#5748).

use std::collections::HashSet;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::set_image_decoder;
use cadcraft_engine::doc::{Entity, EntityKind, Handle};
use serde_json::{Value, json};

/// A picture of one pixel.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// A session with a circle, a line over it and a text over both, and their handles in an order
/// that is none of the two ways through the draw order.
fn stack() -> (Session, Vec<Handle>) {
    let mut s = Session::new();
    s.execute("circle", &json!({"center": [0, 0], "radius": 2})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap();
    s.execute("text", &json!({"at": [0, 0], "height": 1, "text": "A"})).unwrap();
    let h: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    (s, vec![h[1], h[2], h[0]])
}

fn hex(hs: &[Handle]) -> Value {
    json!(hs.iter().map(|h| h.hex()).collect::<Vec<_>>())
}

fn with(hs: &[Handle], mut p: Value) -> Value {
    p["handles"] = hex(hs);
    p
}

/// What `entities` are, from the bottom up.
fn kinds<'a>(entities: impl Iterator<Item = &'a std::sync::Arc<Entity>>) -> String {
    let letter = |e: &std::sync::Arc<Entity>| match &e.kind {
        EntityKind::Circle(_) => 'C',
        EntityKind::Line(_) => 'L',
        EntityKind::Text(_) => 'T',
        EntityKind::Image(_) => 'I',
        k => panic!("{k:?}"),
    };
    entities.map(letter).collect()
}

/// What model space holds besides `old`, from the bottom up.
fn new_kinds(s: &Session, old: &[Handle]) -> String {
    let old: HashSet<Handle> = old.iter().copied().collect();
    kinds(s.doc().unwrap().model.iter().filter(|e| !old.contains(&e.handle)))
}

#[test]
fn copies_lie_on_each_other_as_the_originals_do() {
    let flat = |p: Value| {
        let mut p = p;
        p["associative"] = json!(false);
        p
    };
    for (command, p, times) in [
        ("copy", json!({"from": [0, 0], "to": [20, 0], "count": 2}), 2),
        ("mirror", json!({"p1": [20, 0], "p2": [20, 1]}), 1),
        ("rotate", json!({"base": [20, 0], "angle": 90, "copy": true}), 1),
        ("scale", json!({"base": [20, 0], "factor": 2, "copy": true}), 1),
        ("scale", json!({"base": [20, 0], "x": 2, "y": 2, "copy": true}), 1),
        ("copytolayer", json!({"layer": "NEW"}), 1),
        ("arrayrect", flat(json!({"rows": 1, "cols": 3, "colSpacing": 20})), 2),
        ("arraypolar", flat(json!({"center": [20, 0], "count": 3})), 2),
        ("mocoro", json!({"base": [0, 0], "ops": [{"copy": [20, 0]}]}), 1),
        ("grip.move", json!({"base": [0, 0], "to": [20, 0], "copy": true}), 1),
        ("grip.mirror", json!({"base": [20, 0], "to": [20, 1], "copy": true}), 1),
    ] {
        let (mut s, hs) = stack();
        let separate_array = p["associative"] == false;
        let r = s.execute(command, &with(&hs, p)).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert_eq!(new_kinds(&s, &hs), "CLT".repeat(times), "{command}");
        // The answer still names the copies in the order of the selection: callers pair the two. That
        // of an array of separate objects only counts them.
        if !separate_array {
            let out = r["handles"].as_array().unwrap_or_else(|| panic!("{command}: {r}"));
            let d = s.doc().unwrap();
            let named = out.iter().map(|h| d.entity(Handle::parse_hex(h.as_str().unwrap()).unwrap()).unwrap());
            assert_eq!(kinds(named), "LTC".repeat(times), "{command}");
        }
    }
}

#[test]
fn grips_stretched_as_copies_keep_their_order() {
    let (mut s, hs) = stack();
    let grips: Vec<Value> = hs.iter().map(|h| json!([h.hex(), 0])).collect();
    s.execute("grip.stretch", &json!({"grips": grips, "delta": [20, 0], "copy": true})).unwrap();
    assert_eq!(new_kinds(&s, &hs), "CLT");
}

#[test]
fn what_is_pasted_keeps_its_order() {
    for command in ["copyclip", "cutclip"] {
        let (mut s, hs) = stack();
        s.execute(command, &with(&hs, json!({}))).unwrap();
        s.execute("pasteclip", &json!({"at": [20, 0]})).unwrap();
        assert_eq!(new_kinds(&s, &hs), "CLT", "{command}");
    }
}

#[test]
fn objects_moved_to_a_layout_keep_their_order() {
    let (mut s, hs) = stack();
    s.execute("chspace", &with(&hs, json!({}))).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(kinds(d.layouts.iter().flat_map(|l| l.entities.iter()).filter(|e| hs.contains(&e.handle))), "CLT");
}

#[test]
fn a_block_draws_its_objects_as_they_were() {
    for keep in ["retain", "convert", "delete"] {
        let (mut s, hs) = stack();
        s.execute("block", &with(&hs, json!({"name": "B", "base": [0, 0], "keep": keep}))).unwrap();
        assert_eq!(kinds(s.doc().unwrap().block("B").unwrap().entities.iter()), "CLT", "{keep}");
    }
}

/// What the blocks of the array `h` draw, of each block with objects of the stack.
fn sources(s: &Session) -> Vec<String> {
    let stacks = s.doc().unwrap().blocks.values().filter(|b| b.entities.iter().any(|e| matches!(e.kind, EntityKind::Text(_))));
    stacks.map(|b| kinds(b.entities.iter())).collect()
}

#[test]
fn an_associative_array_draws_its_items_as_they_were() {
    let (mut s, hs) = stack();
    let array = s.execute("arrayrect", &with(&hs, json!({"rows": 1, "cols": 2, "colSpacing": 20, "associative": true}))).unwrap()["handle"].clone();
    assert_eq!(sources(&s), ["CLT"]);

    // Other objects in the place of an item.
    let (other, hs) = stack();
    for e in other.doc().unwrap().model.iter() {
        s.add_entity(e.kind.clone()).unwrap();
    }
    let new: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).filter(|h| h.hex() != array.as_str().unwrap()).collect();
    assert_eq!(new.len(), hs.len());
    let picked = hex(&[new[1], new[2], new[0]]);
    s.execute("arrayedit", &json!({"handle": array, "replace": {"handles": picked, "base": [0, 0], "items": [[1, 0, 0]]}})).unwrap();
    assert_eq!(sources(&s), ["CLT", "CLT"]);
}

/// The objects of block `B` in the drawing while it is edited in place.
fn working(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().refedit.as_ref().unwrap().items.iter().map(|i| i.copy).collect()
}

#[test]
fn an_edit_in_place_saves_the_order_it_shows() {
    let in_block = |s: &Session| kinds(s.doc().unwrap().block("B").unwrap().entities.iter());
    let open = || {
        let (mut s, mut hs) = stack();
        hs.sort();
        s.execute("block", &with(&hs, json!({"name": "B", "base": [0, 0], "keep": "convert"}))).unwrap();
        let reference = s.doc().unwrap().model.iter().next().unwrap().handle;
        (s, reference.hex())
    };
    // An object drawn in the edit, and put under the others.
    let (mut s, reference) = open();
    s.execute("refedit", &json!({"handle": reference})).unwrap();
    let old = working(&s);
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    let new: Vec<Handle> = working(&s).into_iter().filter(|h| !old.contains(h)).collect();
    s.execute("draworder", &json!({"handles": hex(&new), "order": "under", "reference": hex(&old[1..2])})).unwrap();
    s.execute("refclose", &json!({"save": true})).unwrap();
    assert_eq!(in_block(&s), "CCLT");

    // The same with the topmost object moved to a layout during the edit: it is still saved in the block.
    let (mut s, reference) = open();
    s.execute("refedit", &json!({"handle": reference})).unwrap();
    let old = working(&s);
    s.execute("chspace", &json!({"handles": hex(&old[2..])})).unwrap();
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    let new: Vec<Handle> = working(&s).into_iter().filter(|h| !old.contains(h)).collect();
    s.execute("draworder", &json!({"handles": hex(&new), "order": "under", "reference": hex(&old[1..2])})).unwrap();
    s.execute("refclose", &json!({"save": true})).unwrap();
    assert_eq!(in_block(&s), "CCLT");

    // A picture attached in the edit, and a text drawn over it.
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
    let (mut s, reference) = open();
    s.execute("refedit", &json!({"handle": reference})).unwrap();
    s.execute("imageattach", &json!({"path": "map.png", "data": PNG})).unwrap();
    s.execute("text", &json!({"at": [0, 0], "height": 1, "text": "B"})).unwrap();
    s.execute("refclose", &json!({"save": true})).unwrap();
    assert_eq!(in_block(&s), "CLTIT");

    // Objects of the drawing put in the block go over its own, in their order.
    let (mut s, reference) = open();
    s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap();
    let mut outside: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).filter(|h| h.hex() != reference).collect();
    outside.reverse();
    s.execute("refedit", &json!({"handle": reference})).unwrap();
    s.execute("refset", &json!({"add": hex(&outside)})).unwrap();
    s.execute("refclose", &json!({"save": true})).unwrap();
    assert_eq!(in_block(&s), "CLTCL");

    // Objects that are not in the working set keep their place among the others.
    let (mut s, reference) = open();
    let middle = s.doc().unwrap().block("B").unwrap().entities.iter().nth(1).unwrap().handle;
    s.execute("refedit", &json!({"handle": reference, "objects": [middle.hex()]})).unwrap();
    s.execute("refclose", &json!({"save": true})).unwrap();
    assert_eq!(in_block(&s), "CLT");

    // Taking an object out of the working set and back changes nothing in the drawing.
    for and_back in [false, true] {
        let (mut s, reference) = open();
        s.execute("refedit", &json!({"handle": reference})).unwrap();
        let middle = working(&s)[1];
        let shown: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
        s.execute("refset", &json!({"remove": [middle.hex()]})).unwrap();
        if and_back {
            let out = s.doc().unwrap().refedit.as_ref().unwrap().ghosts[0].0;
            s.execute("refset", &json!({"add": [out.hex()]})).unwrap();
        }
        let now: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
        let at = |list: &[Handle], h: Handle| list.iter().position(|o| *o == h);
        for h in shown.iter().filter(|h| **h != middle) {
            assert_eq!(at(&now, *h), at(&shown, *h), "on the screen too");
        }
        s.execute("refclose", &json!({"save": true})).unwrap();
        assert_eq!(in_block(&s), "CLT", "back: {and_back}");
    }
}
