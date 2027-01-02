//! TEXTMASK puts a mask behind texts and TEXTUNMASK takes it away (#5666).

use cadcraft_color::Color;
use cadcraft_doc::{Drawing, Entity, EntityKind, Handle};
use cadcraft_engine::Session;
use cadcraft_geom::{Vec2, point_in_polygon};
use serde_json::{Value, json};

fn session() -> Session {
    let mut s = Session::new();
    s.execute("new", &json!({})).unwrap();
    s
}

fn handles(v: &Value) -> Vec<Handle> {
    v["handles"].as_array().unwrap_or_else(|| panic!("no handles in {v}")).iter().map(|h| Handle::parse_hex(h.as_str().unwrap()).unwrap()).collect()
}

fn made(s: &mut Session, cmd: &str, p: Value) -> Handle {
    let v = s.execute(cmd, &p).unwrap();
    v.get("handle").map_or_else(|| handles(&v)[0], |h| Handle::parse_hex(h.as_str().unwrap()).unwrap())
}

fn text(s: &mut Session, x: f64, value: &str) -> Handle {
    made(s, "text", json!({"at": [x, 0], "height": 2, "rotation": 30, "text": value}))
}

fn change(s: &mut Session, h: Handle, f: impl FnOnce(&mut Entity)) {
    s.doc_mut().unwrap().modify_entity(h, f).unwrap();
}

fn set_text(s: &mut Session, h: Handle, value: &str) {
    change(s, h, |e| {
        let EntityKind::Text(t) = &mut e.kind else { panic!() };
        t.value = value.into();
    });
}

fn doc(s: &Session) -> &Drawing {
    s.doc().unwrap()
}

fn with(hs: &[Handle], mut p: Value) -> Value {
    p["handles"] = json!(hs.iter().map(|h| h.hex()).collect::<Vec<_>>());
    p
}

fn mask(s: &mut Session, hs: &[Handle], p: Value) -> Vec<Handle> {
    handles(&s.execute("textmask", &with(hs, p)).unwrap())
}

/// The mask's corners, round it.
fn outline(d: &Drawing, h: Handle) -> Vec<Vec2> {
    match &d.entity(h).unwrap().kind {
        EntityKind::Wipeout(w) => w.boundary.clone(),
        EntityKind::Solid(f) => [0, 1, 3, 2].map(|i| f.corners[i].xy()).to_vec(),
        k => panic!("not a mask: {k:?}"),
    }
}

fn covers(d: &Drawing, mask: Handle, text: Handle) -> bool {
    let strokes = match &d.entity(text).unwrap().kind {
        EntityKind::Text(t) => cadcraft_render::place_text_entity(d, t, &t.value).0.strokes,
        EntityKind::MText(m) => cadcraft_render::layout_mtext_entity(d, m).strokes,
        k => panic!("not text: {k:?}"),
    };
    let o = outline(d, mask);
    let mut ink = strokes.into_iter().flatten().peekable();
    assert!(ink.peek().is_some());
    ink.all(|p| point_in_polygon(&o, p))
}

fn order(d: &Drawing) -> Vec<Handle> {
    d.model.iter().map(|e| e.handle).collect()
}

#[test]
fn masks_cover_their_texts_under_them_and_over_everything_else() {
    let mut s = session();
    let (a, b) = (text(&mut s, 0.0, "gym"), text(&mut s, 6.0, "A-101"));
    let m = made(&mut s, "mtext", json!({"at": [40, 40], "height": 2, "text": "one\\Ptwo and more"}));
    // Drawn after the texts, as a hatch over a finished plan is.
    let line = made(&mut s, "line", json!({"points": [[0, 0], [50, 40]]}));
    for p in [json!({}), json!({"type": "solid", "color": "red", "offset": 0.1})] {
        let solid = p.get("type").is_some();
        let masks = mask(&mut s, &[b, m, a], p);
        let d = doc(&s);
        assert!([a, b, m].iter().zip(&masks).all(|(t, k)| covers(d, *k, *t)), "the masks come in draw order");
        assert_eq!(order(d), [&[line], &masks[..], &[a, b, m]].concat(), "no mask over a text");
        for k in &masks {
            let e = d.entity(*k).unwrap();
            assert_eq!(matches!(e.kind, EntityKind::Solid(_)), solid);
            assert_eq!(e.common.color == Color::Index(1), solid);
        }
    }
    assert_eq!(doc(&s).model.len(), 7, "the solids took the place of the wipeouts");
}

#[test]
fn a_larger_offset_makes_a_larger_mask() {
    let mut s = session();
    let t = text(&mut s, 0.0, "A");
    let size = |s: &mut Session, offset: f64| {
        let m = mask(s, &[t], json!({"offset": offset}))[0];
        let o = outline(doc(s), m);
        (o[0].dist(o[1]), o[1].dist(o[2]))
    };
    let (small, large) = (size(&mut s, 0.0), size(&mut s, 1.0));
    assert!(large.0 > small.0 && large.1 > small.1, "{small:?} {large:?}");
}

#[test]
fn text_and_mask_go_together_and_a_changed_text_gets_a_new_mask() {
    let mut s = session();
    let t = text(&mut s, 0.0, "A");
    let first = mask(&mut s, &[t], json!({}))[0];
    assert_eq!(doc(&s).groups.len(), 1);
    s.execute("copy", &with(&[t, first], json!({"from": [0, 0], "to": [30, 0]}))).unwrap();
    assert_eq!(doc(&s).groups.len(), 2, "the copy is a pair too");
    let copy = doc(&s).groups[1].members.clone();
    let copied = *copy.iter().find(|h| matches!(doc(&s).entity(**h).unwrap().kind, EntityKind::Text(_))).unwrap();
    assert_eq!(order(doc(&s)).last(), Some(&copied), "the copied text is over its mask");

    set_text(&mut s, copied, "a much longer text");
    let new = mask(&mut s, &copy, json!({}))[0];
    let d = doc(&s);
    assert!(covers(d, new, copied));
    assert!(d.entity(first).is_some(), "the mask of the first text is left alone");
    assert_eq!((d.model.len(), d.groups.len()), (4, 2));
    assert!(d.groups[1].members.contains(&copied) && d.groups[1].members.contains(&new));
}

/// What `entities` are, from the bottom up.
fn kinds<'a>(entities: impl Iterator<Item = &'a std::sync::Arc<Entity>>) -> Vec<&'a str> {
    entities.map(|e| e.kind.dxf_name()).collect()
}

/// A click on the text picks it before its mask.
#[test]
fn a_label_is_over_its_mask_wherever_it_is_put() {
    let labelled = || {
        let mut s = session();
        let t = text(&mut s, 0.0, "A");
        let m = mask(&mut s, &[t], json!({}))[0];
        (s, [t, m])
    };
    for (cmd, p) in
        [("mirror", json!({"p1": [50, 0], "p2": [50, 1]})), ("arrayrect", json!({"rows": 1, "cols": 2, "colSpacing": 50, "associative": false}))]
    {
        let (mut s, pair) = labelled();
        s.execute(cmd, &with(&pair, p)).unwrap();
        assert_eq!(kinds(doc(&s).model.iter()), ["WIPEOUT", "TEXT", "WIPEOUT", "TEXT"], "{cmd}");
    }
    let (mut s, pair) = labelled();
    s.execute("cutclip", &with(&pair, json!({}))).unwrap();
    s.execute("pasteclip", &json!({"at": [50, 0]})).unwrap();
    assert_eq!(kinds(doc(&s).model.iter()), ["WIPEOUT", "TEXT"]);
    let (mut s, pair) = labelled();
    s.execute("block", &with(&pair, json!({"name": "LABEL", "base": [0, 0]}))).unwrap();
    assert_eq!(kinds(doc(&s).block("LABEL").unwrap().entities.iter()), ["WIPEOUT", "TEXT"]);
}

/// A block has no groups: what the Block Editor saves parts mask and text, and the command says so.
#[test]
fn a_mask_made_in_the_block_editor_is_parted_from_its_text_as_the_command_says() {
    let mut s = session();
    let inner = text(&mut s, 0.0, "A");
    s.execute("block", &with(&[inner], json!({"name": "TAG", "base": [0, 0], "keep": "convert"}))).unwrap();
    s.execute("bedit", &json!({"name": "TAG"})).unwrap();
    let t = order(doc(&s));
    let v = s.execute("textmask", &with(&t, json!({}))).unwrap();
    assert!(v["message"].as_str().is_some_and(|m| m.contains("no longer tied")), "{v}");
    s.execute("bclose", &json!({"save": true})).unwrap();
    assert_eq!(kinds(doc(&s).block("TAG").unwrap().entities.iter()), ["WIPEOUT", "TEXT"]);
    s.execute("bedit", &json!({"name": "TAG"})).unwrap();
    let (m, t) = (order(doc(&s))[0], order(doc(&s))[1]);
    assert_eq!(s.execute("textunmask", &with(&[t], json!({}))).unwrap()["removed"], 0);
    assert_eq!(s.execute("textunmask", &with(&[m], json!({}))).unwrap()["removed"], 1);
}

/// The mask reaches past the frames TCIRCLE draws with the same gap.
#[test]
fn a_frame_round_the_text_stays_over_its_mask() {
    for shape in ["circle", "slot", "rectangle"] {
        let mut s = session();
        let t = text(&mut s, 0.0, "A-101");
        let frame = made(&mut s, "tcircle", with(&[t], json!({"shape": shape})));
        let other = made(&mut s, "circle", json!({"center": [1, 1], "radius": 3}));
        let m = mask(&mut s, &[t], json!({}))[0];
        assert_eq!(order(doc(&s)), [other, m, frame, t], "{shape}");
    }
}

/// The drawing area does not hide the lines yet, so the answer does not pass it off as done.
#[test]
fn a_solid_mask_says_that_the_screen_can_show_lines_over_it() {
    let mut s = session();
    let t = text(&mut s, 0.0, "A");
    let message = |s: &mut Session, p: Value| s.execute("textmask", &with(&[t], p)).unwrap()["message"].as_str().map(str::to_string);
    assert!(message(&mut s, json!({"type": "solid"})).is_some_and(|m| m.contains("solid mask")));
    assert_eq!(message(&mut s, json!({})), None);
    let mark = s.log_mark();
    s.set_selection(Vec::new());
    s.script("TEXTMASK\nT\nS\n\nALL\n\n").unwrap();
    assert!(s.log_since(mark).iter().any(|l| l.contains("solid mask")), "typed, too: {:?}", s.log_since(mark));
}

#[test]
fn a_new_mask_does_not_cover_a_text_masked_before() {
    let mut s = session();
    let (a, b, c) = (text(&mut s, 0.0, "A"), text(&mut s, 1.0, "B"), text(&mut s, 2.0, "C"));
    mask(&mut s, &[a, b], json!({}));
    for t in [a, c] {
        let new = mask(&mut s, &[t], json!({}))[0];
        let order = order(doc(&s));
        let at = |h: Handle| order.iter().position(|o| *o == h).unwrap();
        assert!(at(a) > at(new) && at(b) > at(new), "{order:?}");
    }
}

#[test]
fn a_new_mask_moves_only_the_masked_texts_it_touches() {
    for locked in [true, false] {
        let mut s = session();
        s.execute("layer.new", &json!({"name": "NOTES"})).unwrap();
        let (a, near, far) = (text(&mut s, 0.0, "A"), text(&mut s, 0.5, "B"), text(&mut s, 90.0, "C"));
        change(&mut s, a, |e| e.common.layer = "NOTES".into());
        mask(&mut s, &[a], json!({}));
        s.execute("layer.set", &json!({"name": "NOTES", "locked": locked})).unwrap();
        let over = made(&mut s, "wipeout", json!({"points": [[-5, -5], [5, -5], [5, 5], [-5, 5]]}));
        let above = |s: &Session, h: Handle, other: Handle| {
            let order = order(doc(s));
            order.iter().position(|o| *o == h) > order.iter().position(|o| *o == other)
        };
        mask(&mut s, &[far], json!({}));
        assert!(above(&s, over, a), "what was drawn over a text far away stays over it (locked: {locked})");
        let new = mask(&mut s, &[near], json!({}))[0];
        assert!(above(&s, a, new), "a text is not hidden by the mask of its neighbour (locked: {locked})");
    }
}

/// A text that is not in the working set is drawn under the mask made beside it: it can't be edited.
#[test]
fn a_mask_made_during_refedit_leaves_the_texts_outside_it_alone() {
    let mut s = session();
    let inner = text(&mut s, 0.0, "A");
    s.execute("block", &with(&[inner], json!({"name": "TAG", "base": [0, 0], "keep": "convert"}))).unwrap();
    let tag = order(doc(&s))[0];
    let host = text(&mut s, 0.5, "B");
    mask(&mut s, &[host], json!({}));
    let working = s.execute("refedit", &json!({"handle": tag.hex()})).unwrap();
    let working: Vec<Handle> = working["working"].as_array().unwrap().iter().map(|h| Handle::parse_hex(h.as_str().unwrap()).unwrap()).collect();
    let before = order(doc(&s));
    let v = s.execute("textmask", &with(&working, json!({}))).unwrap();
    assert!(v["message"].as_str().is_some_and(|m| m.contains("no longer tied")), "{v}");
    let new = handles(&v)[0];
    let d = doc(&s);
    assert!(d.refedit.is_some() && covers(d, new, working[0]));
    let rest = |o: &[Handle]| o.iter().copied().filter(|h| *h != new && !working.contains(h)).collect::<Vec<_>>();
    assert_eq!(rest(&order(d)), rest(&before));

    // Saved, the block has the text over its mask, and the two are as apart as the message says.
    s.execute("refclose", &json!({"save": true})).unwrap();
    assert_eq!(kinds(doc(&s).block("TAG").unwrap().entities.iter()), ["WIPEOUT", "TEXT"]);
    let again = s.execute("refedit", &json!({"handle": tag.hex()})).unwrap();
    let again: Vec<Handle> = again["working"].as_array().unwrap().iter().map(|h| Handle::parse_hex(h.as_str().unwrap()).unwrap()).collect();
    let is_text = |h: &Handle| matches!(doc(&s).entity(*h).unwrap().kind, EntityKind::Text(_));
    let (words, masks): (Vec<Handle>, Vec<Handle>) = again.iter().partition(|h| is_text(h));
    assert!(covers(doc(&s), masks[0], words[0]));
    assert_eq!(s.execute("textunmask", &with(&words, json!({}))).unwrap()["removed"], 0, "the text does not lead to it");
    assert_eq!(s.execute("textunmask", &with(&masks, json!({}))).unwrap()["removed"], 1, "selected itself, it goes");
}

/// Picking one object of a group picks the mask with the text.
#[test]
fn a_mask_joins_the_groups_its_text_is_in() {
    let mut s = session();
    let (a, leader, other) = (text(&mut s, 0.0, "A"), text(&mut s, 30.0, "L"), text(&mut s, 60.0, "O"));
    s.execute("group", &with(&[a, leader], json!({"name": "NOTE"}))).unwrap();
    s.execute("group", &with(&[other], json!({"name": "OTHER"}))).unwrap();
    let members = |s: &Session, name: &str| doc(s).groups.iter().find(|g| g.name == name).unwrap().members.clone();
    let first = mask(&mut s, &[a], json!({}))[0];
    assert_eq!(members(&s, "NOTE"), [a, leader, first]);
    let second = mask(&mut s, &[a], json!({}))[0];
    assert_eq!(members(&s, "NOTE"), [a, leader, second], "the new mask takes the place of the old one");
    assert_eq!(members(&s, "OTHER"), [other]);
    assert_eq!(s.execute("textunmask", &with(&[a], json!({}))).unwrap()["removed"], 1);
    assert_eq!(members(&s, "NOTE"), [a, leader]);
    assert_eq!(doc(&s).groups.len(), 2);
}

/// A group that holds the mask and not its text keeps the mask when that is made anew.
#[test]
fn a_new_mask_takes_the_place_of_the_old_one_in_groups_without_the_text() {
    let mut s = session();
    let (a, leader) = (text(&mut s, 0.0, "A"), text(&mut s, 30.0, "L"));
    let old = mask(&mut s, &[a], json!({}))[0];
    s.execute("group", &with(&[old, leader], json!({"name": "NOTE"}))).unwrap();
    let new = mask(&mut s, &[a], json!({}))[0];
    let d = doc(&s);
    assert!(d.entity(old).is_none());
    assert_eq!(d.groups.iter().find(|g| g.name == "NOTE").unwrap().members, [leader, new]);
}

/// An unnamed group the user made of the text alone is not one of TEXTMASK's.
#[test]
fn textunmask_leaves_the_groups_it_did_not_make() {
    let mut s = session();
    let a = text(&mut s, 0.0, "A");
    s.execute("group", &with(&[a], json!({}))).unwrap();
    let before = doc(&s).groups.clone();
    assert_eq!(before.len(), 1);
    mask(&mut s, &[a], json!({}));
    assert_eq!(s.execute("textunmask", &with(&[a], json!({}))).unwrap()["removed"], 1);
    assert_eq!(doc(&s).groups, before);
}

/// A text that shows only at another annotation scale, or is larger there, is not found behind a
/// mask when that scale is chosen again.
#[test]
fn a_new_mask_does_not_cover_a_masked_text_at_its_other_scales() {
    let mut s = session();
    for (name, value) in [("ANNOALLVISIBLE", 0), ("ANNOAUTOSCALE", 0)] {
        s.execute("setvar", &json!({"name": name, "value": value})).unwrap();
    }
    let small = doc(&s).current_anno_scale();
    s.execute("setvar", &json!({"name": "CANNOSCALE", "value": "1:10"})).unwrap();
    let large = doc(&s).current_anno_scale();
    assert!(large.factor() > small.factor() * 5.0, "{small:?} {large:?}");

    let (hidden, grows, far) = (text(&mut s, 0.0, "A"), text(&mut s, 40.0, "BBBB"), text(&mut s, 900.0, "C"));
    change(&mut s, hidden, |e| e.common.anno_scales = vec![small.clone()]);
    change(&mut s, grows, |e| e.common.anno_scales = vec![small.clone(), large.clone()]);
    change(&mut s, far, |e| e.common.anno_scales = vec![small.clone(), large]);
    s.execute("setvar", &json!({"name": "CANNOSCALE", "value": small.name})).unwrap();
    mask(&mut s, &[hidden, grows, far], json!({}));

    // Beside `grows` as it is now, and under it at the larger scale.
    let beside = text(&mut s, 50.0, "D");
    let new = mask(&mut s, &[beside], json!({}))[0];
    let at = |s: &Session, h: Handle| order(doc(s)).iter().position(|o| *o == h);
    assert!(at(&s, grows) > at(&s, new), "it is larger at its other scale");
    assert!(at(&s, far) < at(&s, new), "out of reach at both scales");

    s.execute("setvar", &json!({"name": "CANNOSCALE", "value": "1:10"})).unwrap();
    let over = text(&mut s, 0.5, "E");
    let new = mask(&mut s, &[over], json!({}))[0];
    assert!(at(&s, hidden) > at(&s, new), "it does not show at this scale");
}

#[test]
fn textunmask_takes_away_the_masks_and_the_groups_made_for_them() {
    let mut s = session();
    let (a, b, c) = (text(&mut s, 0.0, "A"), text(&mut s, 20.0, "B"), text(&mut s, 40.0, "C"));
    let own = made(&mut s, "wipeout", json!({"points": [[0, 0], [5, 0], [5, 5]]}));
    s.execute("group", &with(&[c, own], json!({"name": "MINE"}))).unwrap();
    let masks = mask(&mut s, &[a, b], json!({}));
    // By its text or by itself.
    let v = s.execute("textunmask", &with(&[a, masks[1], c, own], json!({}))).unwrap();
    assert_eq!(v["removed"], 2, "{v}");
    let d = doc(&s);
    assert!(d.entity(own).is_some(), "a wipeout drawn by hand is no mask of TEXTMASK");
    assert_eq!(d.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["MINE"]);
    assert_eq!(d.model.len(), 4);
    let undo = s.state().unwrap().undo.len();
    let v = s.execute("textunmask", &with(&[a], json!({}))).unwrap();
    assert!(v["removed"] == 0 && v["message"].is_string(), "{v}");
    assert_eq!(s.state().unwrap().undo.len(), undo, "nothing to undo");

    // Apart from its text, a mask is still one when it is picked itself.
    let m = mask(&mut s, &[a], json!({}))[0];
    s.execute("ungroup", &with(&[a], json!({}))).unwrap();
    assert!(doc(&s).groups.iter().all(|g| !g.members.contains(&m)));
    assert_eq!(s.execute("textunmask", &with(&[a], json!({}))).unwrap()["removed"], 0);
    assert_eq!(s.execute("textunmask", &with(&[m], json!({}))).unwrap()["removed"], 1);
}

#[test]
fn a_saved_drawing_still_knows_its_masks() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut s = session();
    let (a, b) = (text(&mut s, 0.0, "A"), text(&mut s, 30.0, "B"));
    mask(&mut s, &[a], json!({}));
    mask(&mut s, &[b], json!({"type": "solid"}));
    for name in ["m.dxf", "m.dwg"] {
        let bytes = cadcraft_io::write(doc(&s), name).unwrap();
        let back = cadcraft_io::read(&bytes, name).unwrap();
        let mut t = Session::empty();
        t.open_drawing(back, name, None);
        let kinds = |s: &Session| doc(s).model.iter().map(|e| std::mem::discriminant(&e.kind)).collect::<Vec<_>>();
        assert_eq!(kinds(&t), kinds(&s), "{name}: each mask stays under its text");
        let texts: Vec<Handle> = doc(&t).model.iter().filter(|e| matches!(e.kind, EntityKind::Text(_))).map(|e| e.handle).collect();
        mask(&mut t, &texts, json!({}));
        assert_eq!(doc(&t).model.len(), 4, "{name}: the masks are replaced");
        t.execute("textunmask", &with(&texts, json!({}))).unwrap();
        assert_eq!((order(doc(&t)), doc(&t).groups.len()), (texts, 0), "{name}");
    }
}

#[test]
fn a_mask_is_on_the_layer_of_its_text_and_locked_ones_stay() {
    let mut s = session();
    s.execute("layer.new", &json!({"name": "NOTES"})).unwrap();
    let (a, b) = (text(&mut s, 0.0, "A"), text(&mut s, 20.0, "B"));
    change(&mut s, a, |e| e.common.layer = "NOTES".into());
    let m = mask(&mut s, &[a], json!({}))[0];
    assert_eq!(doc(&s).entity(m).unwrap().common.layer, "NOTES");
    s.execute("layer.set", &json!({"name": "NOTES", "locked": true})).unwrap();
    let v = s.execute("textmask", &with(&[a, b], json!({}))).unwrap();
    assert_eq!((handles(&v).len(), v["locked"].as_u64()), (1, Some(1)), "{v}");
    let before = doc(&s).model.len();
    assert!(s.execute("textmask", &with(&[a], json!({}))).is_err());
    let v = s.execute("textunmask", &with(&[a], json!({}))).unwrap();
    assert!(v["removed"] == 0 && v["locked"] == 1, "{v}");
    // The text on another layer now, its mask still on the locked one.
    change(&mut s, a, |e| e.common.layer = "0".into());
    assert!(s.execute("textmask", &with(&[a], json!({}))).is_err(), "it would have two masks");
    assert_eq!(doc(&s).model.len(), before);
}

#[test]
fn what_can_not_be_masked_is_refused_or_counted() {
    let mut s = session();
    let t = text(&mut s, 0.0, "A");
    let blank = text(&mut s, 9.0, "A");
    set_text(&mut s, blank, "  ");
    let line = made(&mut s, "line", json!({"points": [[0, 0], [5, 5]]}));
    for p in [
        json!({"offset": -1}),
        json!({"offset": 1e308}),
        json!({"type": "3dface"}),
        json!({"color": 1}),
        json!({"type": "solid", "color": "ByLayer"}),
        json!({"type": "solid", "color": 300}),
    ] {
        assert!(s.execute("textmask", &with(&[t], p.clone())).is_err(), "{p}");
    }
    assert!(s.execute("textmask", &with(&[blank, line], json!({}))).is_err());
    assert_eq!((doc(&s).model.len(), doc(&s).groups.len()), (3, 0));
    let v = s.execute("textmask", &with(&[t, t, blank, line], json!({}))).unwrap();
    assert_eq!((handles(&v).len(), v["ignored"].as_u64()), (1, Some(2)), "{v}");
}

#[test]
fn typed_it_takes_the_settings_at_the_selection_and_keeps_them() {
    let mut s = session();
    let (a, b) = (text(&mut s, 0.0, "A"), text(&mut s, 20.0, "B"));
    s.script("TEXTMASK\nT\n").unwrap();
    let prompt = s.current_prompt().unwrap().display();
    assert!(!prompt.contains(" or ["), "only its options answer it: {prompt}");
    s.script("S\n").unwrap();
    s.cmdline("bylayer").unwrap();
    assert!(s.take_refusal().is_some(), "a mask has a colour of its own");
    s.script("10,20,30\nO\n").unwrap();
    s.cmdline("-2").unwrap();
    assert!(s.take_refusal().is_some());
    s.script("0.5\nALL\n").unwrap();
    assert_eq!(s.preview(Vec2::ZERO).len(), 2, "the masks show before they are made");
    s.script("\n").unwrap();
    assert!(s.active_command_id().is_none());
    assert_eq!(doc(&s).model.len(), 4);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!((order(doc(&s)), doc(&s).groups.len()), (vec![a, b], 0), "one step takes all of it back");
    // Selected first, it masks at once with the settings of the last time.
    s.set_selection(vec![a]);
    s.cmdline("TEXTMASK").unwrap();
    assert!(s.active_command_id().is_none());
    let d = doc(&s);
    let m = d.model.iter().find(|e| matches!(e.kind, EntityKind::Solid(_))).unwrap();
    assert_eq!(m.common.color, Color::parse("10,20,30").unwrap());
    s.script("TEXTUNMASK\nALL\n\n").unwrap();
    assert_eq!(order(doc(&s)), [b, a]);
}

/// The groups are found and made in one go, not once for each text.
#[test]
fn a_drawing_full_of_texts_is_masked_and_unmasked() {
    let mut s = session();
    let one = text(&mut s, 0.0, "1");
    let e = doc(&s).entity(one).unwrap().as_ref().clone();
    for _ in 0..3000 {
        s.doc_mut().unwrap().add(&cadcraft_doc::Space::Model, e.common.clone(), e.kind.clone()).unwrap();
    }
    let texts = order(doc(&s));
    assert_eq!(mask(&mut s, &texts, json!({})).len(), texts.len());
    assert_eq!(mask(&mut s, &texts, json!({})).len(), texts.len());
    assert_eq!((doc(&s).model.len(), doc(&s).groups.len()), (2 * texts.len(), texts.len()));
    s.execute("textunmask", &with(&texts, json!({}))).unwrap();
    assert_eq!((order(doc(&s)), doc(&s).groups.len()), (texts, 0));
}
