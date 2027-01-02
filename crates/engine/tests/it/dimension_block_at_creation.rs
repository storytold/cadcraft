//! A dimension names its anonymous `*D` block, and the drawing has that block with the
//! dimension's graphics, from the command that made it on (#2421): through edits, copies, erase,
//! undo and a save, which neither renames the block nor writes a second one. An associated
//! dimension's measurement follows its object at once.

use std::collections::HashSet;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Dimension, Drawing, EntityKind, Handle};
use serde_json::{Value, json};

/// The handle a command result names.
fn handle(r: &Value) -> String {
    r["handle"].as_str().unwrap().to_string()
}

/// A horizontal linear dimension from (0, 0) to (`to`, 0).
fn linear(s: &mut Session, to: f64) -> String {
    handle(&s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [to, 0], "at": [to / 2.0, 3] })).unwrap())
}

/// A circle of radius 5 at (`x`, 0).
fn circle(s: &mut Session, x: f64) -> String {
    handle(&s.execute("circle", &json!({ "center": [x, 0], "radius": 5 })).unwrap())
}

/// A line from `a` to `b`.
fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> String {
    s.execute("line", &json!({ "points": [a, b] })).unwrap()["handles"][0].as_str().unwrap().to_string()
}

/// One dimension of each kind: linear, aligned, radius, diameter and angular.
fn one_of_each(s: &mut Session) -> Vec<String> {
    let mut out = vec![linear(s, 12.5)];
    out.push(handle(&s.execute("dimaligned", &json!({ "p1": [0, 10], "p2": [8, 16], "at": [2, 15] })).unwrap()));
    let c = circle(s, 30.0);
    out.push(handle(&s.execute("dimradius", &json!({ "handle": c })).unwrap()));
    let c = circle(s, 60.0);
    out.push(handle(&s.execute("dimdiameter", &json!({ "handle": c, "at": [57, 0] })).unwrap()));
    out.push(handle(&s.execute("dimangular", &json!({ "vertex": [0, 30], "p1": [10, 30], "p2": [0, 40], "at": [9, 39] })).unwrap()));
    out
}

/// The dimension `h` as the `entities` query reports it.
fn reported(s: &mut Session, h: &str) -> Value {
    let all = s.execute("entities", &json!({ "type": "Dimension" })).unwrap();
    all["entities"].as_array().unwrap().iter().find(|e| e["handle"] == h).unwrap_or_else(|| panic!("no dimension {h}"))["geometry"].clone()
}

/// The block name the `entities` query reports for the dimension `h`.
fn reported_block(s: &mut Session, h: &str) -> Option<String> {
    reported(s, h)["block"].as_str().map(str::to_string)
}

/// The measurement the `entities` query reports for the dimension `h`.
fn reported_measurement(s: &mut Session, h: &str) -> f64 {
    reported(s, h)["measurement"].as_f64().unwrap()
}

/// The dimension `h` of drawing `d`, with its layer.
fn dimension(d: &Drawing, h: &str) -> (Dimension, String) {
    let e = d.entity(Handle::parse_hex(h).unwrap()).unwrap_or_else(|| panic!("no entity {h}"));
    match &e.kind {
        EntityKind::Dimension(dm) => (dm.clone(), e.common.layer.clone()),
        k => panic!("not a dimension: {k:?}"),
    }
}

/// The names of the drawing's `*D` blocks.
fn dim_blocks(d: &Drawing) -> Vec<String> {
    d.blocks.keys().filter(|k| k.starts_with("*D")).cloned().collect()
}

/// The contents of the block `name`, without the handles.
fn contents(d: &Drawing, name: &str) -> Vec<(Common, EntityKind)> {
    let b = d.block(name).unwrap_or_else(|| panic!("no block {name}"));
    b.entities.iter().map(|e| (e.common.clone(), e.kind.clone())).collect()
}

/// The texts of the block `name`.
fn texts(d: &Drawing, name: &str) -> Vec<String> {
    contents(d, name)
        .into_iter()
        .filter_map(|(_, k)| match k {
            EntityKind::MText(t) => Some(t.contents),
            _ => None,
        })
        .collect()
}

/// The block the dimension `h` reports: it exists, holds lines and a text, each object under a
/// handle of its own, and is what the file writer makes for the dimension as it is now.
fn current_block(s: &mut Session, h: &str) -> String {
    let name = reported_block(s, h).unwrap_or_else(|| panic!("dimension {h} reports no block"));
    assert!(name.starts_with("*D"), "{name}");
    let d = s.doc().unwrap();
    let (dm, layer) = dimension(d, h);
    assert_eq!(dm.block.as_deref(), Some(name.as_str()));
    let held = contents(d, &name);
    assert!(held.iter().any(|(_, k)| matches!(k, EntityKind::Line(_))), "{name} has no line");
    assert!(held.iter().any(|(_, k)| matches!(k, EntityKind::MText(_))), "{name} has no text");
    let written: Vec<(Common, EntityKind)> =
        cadcraft_engine::render::dim_block_entities(d, &dm, &layer, false).into_iter().map(|e| (e.common, e.kind)).collect();
    assert_eq!(held, written, "{name} is not the dimension's graphics");
    let handles: HashSet<Handle> = d.block(&name).unwrap().entities.iter().map(|e| e.handle).collect();
    assert_eq!(handles.len(), held.len(), "{name}: handles repeat");
    assert!(handles.iter().all(|x| x.0 != 0 && d.entity(*x).is_none()), "{name}: a handle is missing or taken");
    name
}

/// Each dimension of `hs` names a block of its own that is current, and the drawing has no other
/// `*D` block. Returns the names in the order of `hs`.
fn one_block_each(s: &mut Session, hs: &[String]) -> Vec<String> {
    let names: Vec<String> = hs.iter().map(|h| current_block(s, h)).collect();
    let distinct: HashSet<&String> = names.iter().collect();
    assert_eq!(distinct.len(), hs.len(), "dimensions share a block: {names:?}");
    let mut all = dim_blocks(s.doc().unwrap());
    let mut mine = names.clone();
    all.sort();
    mine.sort();
    assert_eq!(all, mine, "a block without a dimension");
    names
}

/// Every kind of dimension reports its block straight after the command that made it, the block
/// holds its graphics, and no two dimensions share one.
#[test]
fn a_new_dimension_names_its_block() {
    let mut s = Session::new();
    let hs = one_of_each(&mut s);
    one_block_each(&mut s, &hs);
}

/// A save writes each dimension's block once, under the name it has in the session, and leaves
/// the session's names as they were; saving again changes nothing.
#[test]
fn a_save_keeps_the_names_and_writes_each_block_once() {
    let mut s = Session::new();
    let hs = one_of_each(&mut s);
    let names = one_block_each(&mut s, &hs);
    let dxf = cadcraft_io::write_dxf(s.doc().unwrap());
    let back = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    for (h, name) in hs.iter().zip(&names) {
        assert_eq!(dimension(&back, h).0.block.as_ref(), Some(name), "dimension {h} was saved under another block");
        assert_eq!(contents(&back, name).len(), contents(s.doc().unwrap(), name).len(), "{name} was saved with other graphics");
    }
    let mut saved = dim_blocks(&back);
    let mut mine = names.clone();
    saved.sort();
    mine.sort();
    assert_eq!(saved, mine, "the file has a block no dimension names, or lacks one");
    assert_eq!(one_block_each(&mut s, &hs), names, "the save changed the session");
    assert_eq!(cadcraft_io::write_dxf(s.doc().unwrap()), dxf, "a second save differs");
}

/// A save writes a dimension's block from the dimension as it is at the save, not from the copy
/// the session holds: after a change of the drawing's DIMSCALE, which alters the dimension's
/// graphics without changing the dimension, the session's block is behind, and the saved block
/// is the current graphics under the same name.
#[test]
fn a_save_writes_the_block_as_the_dimension_is_now() {
    let mut s = Session::new();
    // A style with DIMSCALE 0 takes the drawing's.
    s.execute("dimstyle", &json!({ "name": "Sheet", "DIMSCALE": 0.0, "current": true })).unwrap();
    let h = linear(&mut s, 10.0);
    let name = current_block(&mut s, &h);
    s.execute("setvar", &json!({ "name": "DIMSCALE", "value": 3.0 })).unwrap();
    assert_eq!(reported_block(&mut s, &h).as_ref(), Some(&name));
    let d = s.doc().unwrap();
    let (dm, layer) = dimension(d, &h);
    let fresh: Vec<(Common, EntityKind)> =
        cadcraft_engine::render::dim_block_entities(d, &dm, &layer, false).into_iter().map(|e| (e.common, e.kind)).collect();
    let held = contents(d, &name);
    // Without this the test would pass with a writer that copies the session's block.
    assert_ne!(held, fresh, "the session's block is current: the save has nothing to make again");
    // What a file gives back for a block with these entities, to compare like with like.
    let through_a_file = |entities: &[(Common, EntityKind)]| -> Vec<(Common, EntityKind)> {
        let mut reference = d.clone();
        let block = std::sync::Arc::make_mut(reference.blocks.get_mut(&name).unwrap());
        let handles: Vec<Handle> = block.entities.iter().map(|e| e.handle).collect();
        assert_eq!(handles.len(), entities.len(), "the block has another number of objects at this scale");
        block.entities = Default::default();
        for (handle, (common, kind)) in handles.into_iter().zip(entities) {
            block.entities.push(cadcraft_engine::doc::Entity { handle, common: common.clone(), kind: kind.clone() });
        }
        block.generated = false;
        contents(&cadcraft_io::read_dxf(cadcraft_io::write_dxf(&reference).as_bytes()).unwrap(), &name)
    };
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
    assert_eq!(dimension(&back, &h).0.block.as_ref(), Some(&name), "the dimension was saved under another block");
    let saved = contents(&back, &name);
    assert_eq!(saved, through_a_file(&fresh), "{name} was not saved with the dimension's graphics as they are now");
    assert_ne!(saved, through_a_file(&held), "{name} was saved with the graphics the session held");
    assert_eq!(dim_blocks(&back), [name], "the file has another dimension block");
}

/// A session whose LISP makes and reads entity lists through the DXF codec, as in the app.
fn lisp_session() -> Session {
    cadcraft_engine::cmd::file::set_entity_codec(cadcraft_engine::cmd::file::EntityCodec {
        groups: cadcraft_io::entity_groups,
        entity: cadcraft_io::entity_from_groups,
    });
    Session::new()
}

/// The handles of the dimensions in model space, in drawing order.
fn dimensions(s: &Session) -> Vec<String> {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Dimension(_))).map(|e| e.handle.hex()).collect()
}

/// `entmake` of a linear dimension from (0, 0) to (10, 0), with no block named.
const ENTMAKE: &str = "(entmake '((0 . \"DIMENSION\") (10 5.0 3.0 0.0) (11 5.0 3.0 0.0) (70 . 32) (13 0.0 0.0 0.0) (14 10.0 0.0 0.0)))";

/// A dimension a routine makes with `entmake`, run by the `lisp` command or typed at the command
/// line, names its block when the routine ends, and a later edit keeps that name.
#[test]
fn a_dimension_a_routine_makes_names_its_block() {
    let by_command = |s: &mut Session| drop(s.execute("lisp", &json!({ "code": ENTMAKE })).unwrap());
    let typed = |s: &mut Session| s.cmdline(ENTMAKE).unwrap();
    let runs: [&dyn Fn(&mut Session); 2] = [&by_command, &typed];
    for run in runs {
        let mut s = lisp_session();
        run(&mut s);
        let hs = dimensions(&s);
        assert_eq!(hs.len(), 1, "the routine made no dimension");
        let names = one_block_each(&mut s, &hs);
        s.execute("move", &json!({ "handles": hs, "delta": [0, 5] })).unwrap();
        assert_eq!(one_block_each(&mut s, &hs), names);
        s.undo().unwrap();
        s.undo().unwrap();
        assert!(dimensions(&s).is_empty() && dim_blocks(s.doc().unwrap()).is_empty(), "undoing the routine left a dimension or a block");
    }
}

/// A routine's copy of a dimension (`entmake` of the list `entget` gives, which names the
/// original's block) gets a block of its own; the original keeps its name through an edit of
/// the copy.
#[test]
fn a_copy_a_routine_makes_gets_a_block_of_its_own() {
    let mut s = lisp_session();
    let h = linear(&mut s, 10.0);
    let name = current_block(&mut s, &h);
    s.execute("lisp", &json!({ "code": "(entmake (entget (entlast)))" })).unwrap();
    let hs = dimensions(&s);
    assert_eq!(hs.len(), 2, "the routine made no copy");
    one_block_each(&mut s, &hs);
    assert_eq!(reported_block(&mut s, &h).as_ref(), Some(&name));
    let copy: Vec<&String> = hs.iter().filter(|x| **x != h).collect();
    s.execute("move", &json!({ "handles": copy, "delta": [0, 5] })).unwrap();
    one_block_each(&mut s, &hs);
    assert_eq!(reported_block(&mut s, &h).as_ref(), Some(&name));
}

/// A dimension a command makes inside a routine has, when the routine ends, the block name the
/// routine read from it (`entget`), also when the routine then copies it or changes it with
/// `entmod`: the block shows the change.
#[test]
fn a_routine_keeps_the_names_its_commands_gave() {
    let made = "(command \"dimlinear\" \"0,0\" \"10,0\" \"5,3\") (setq e (entget (entlast)))";
    let read = "(cdr (assoc 2 e))";
    for (then, dims) in [("", 1), ("(entmake e)", 2), ("(entmod (append e (list (cons 1 \"<> TYP\"))))", 1)] {
        let mut s = lisp_session();
        let r = s.execute("lisp", &json!({ "code": format!("{made} {then} {read}") })).unwrap();
        let hs = dimensions(&s);
        assert_eq!(hs.len(), dims, "`{then}`: {r}");
        let names = one_block_each(&mut s, &hs);
        assert_eq!(r["value"], json!(format!("\"{}\"", names[0])), "`{then}`: the dimension was renamed when the routine ended");
        let marked = texts(s.doc().unwrap(), &names[0]).iter().any(|t| t.contains("TYP"));
        assert_eq!(marked, then.contains("TYP"), "`{then}`: the block does not show the dimension's text");
    }
}

/// A routine that starts in a drawing with one dimension, erases it and makes a dimension with a
/// command: the new dimension may be given the name the erased one's block had, and it has that
/// name still when the routine ends, so the name the routine read stays good. The same holds for
/// the neighbouring orders: OOPS or U after the erase, a copy (`entmake`) of the erased dimension
/// or of the new one, and a command undone inside the routine. A dimension the routine erases and
/// brings back (`entdel` twice, which puts it last) keeps its block, and the copy made meanwhile
/// gets another.
#[test]
fn a_routine_keeps_a_name_its_command_took_over() {
    const ERASE: &str = "(command \"_.ERASE\" @A \"\")";
    const DIM: &str = "(command \"dimlinear\" \"0,20\" \"10,20\" \"5,23\")";
    const LAST: &str = "(cdr (assoc 2 (entget (entlast))))";
    // (the routine, the dimensions afterwards, which of them the routine read the name of,
    // whether the routine leaves the drawing changed and so has an undo step)
    let cases: [(&[&str], usize, usize, bool); 10] = [
        (&[ERASE, DIM, LAST], 1, 0, true),
        (&["(entdel @A)", DIM, LAST], 1, 0, true),
        (&[ERASE, DIM, "(setq e (entget (entlast)))", "(entmake e)", "(cdr (assoc 2 e))"], 2, 0, true),
        (&[ERASE, "(command \"_.OOPS\")", "(cdr (assoc 2 (entget @A)))"], 1, 0, true),
        (&[ERASE, "(command \"_.U\")", "(cdr (assoc 2 (entget @A)))"], 1, 0, false),
        (&["(setq e (entget @A))", ERASE, "(entmake e)", LAST], 1, 0, true),
        (&["(setq e (entget @A))", "(entdel @A)", "(entmake e)", LAST], 1, 0, true),
        (&["(setq a @A e (entget a))", "(entdel a)", "(entmake e)", "(entdel a)", "(cdr (assoc 2 (entget a)))"], 2, 1, true),
        (&[ERASE, DIM, "(command \"_.U\")", DIM, LAST], 1, 0, true),
        (&[DIM, "(command \"_.U\")", DIM, LAST], 2, 1, true),
    ];
    for (parts, dims, read, changed) in cases {
        let mut s = lisp_session();
        let a = linear(&mut s, 10.0);
        let freed = current_block(&mut s, &a);
        let code = parts.join(" ").replace("@A", &format!("(handent \"{a}\")"));
        let r = s.execute("lisp", &json!({ "code": code })).unwrap();
        let hs = dimensions(&s);
        assert_eq!(hs.len(), dims, "`{code}`: {r}");
        let names = one_block_each(&mut s, &hs);
        assert_eq!(r["value"], json!(format!("\"{}\"", names[read])), "`{code}`: the dimension was renamed when the routine ended");
        if parts[..2] == [ERASE, DIM] {
            // Without this the first cases would pass with a command that never reuses a name.
            assert_eq!(names[read], freed, "`{code}`: the command did not take over the erased dimension's name");
        }
        if changed {
            s.undo().unwrap();
        }
        assert_eq!(one_block_each(&mut s, std::slice::from_ref(&a)), [freed], "`{code}`: undoing the routine");
    }
}

/// A block reference that names a dimension's block keeps that block as it is once the dimension
/// is erased. A new dimension that arrives naming the block (a routine's `entmake` of the erased
/// dimension's list, moved first so that its picture differs) does not take it over: it gets a
/// block of its own, and the reference still draws what it drew.
#[test]
fn a_new_dimension_leaves_a_block_a_reference_names() {
    use cadcraft_engine::doc::{Insert, Space};
    let mut s = lisp_session();
    let a = linear(&mut s, 10.0);
    let shared = current_block(&mut s, &a);
    let reference = EntityKind::Insert(Insert { block: shared.clone(), ..Insert::default() });
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), reference).unwrap();
    let drawn = contents(s.doc().unwrap(), &shared);
    // The same dimension 40 units longer, made by the routine after it erased the first.
    let code = "(setq e (subst '(14 50.0 0.0 0.0) (assoc 14 (entget @A)) (entget @A))) (command \"_.ERASE\" @A \"\") (entmake e)";
    s.execute("lisp", &json!({ "code": code.replace("@A", &format!("(handent \"{a}\")")) })).unwrap();
    let hs = dimensions(&s);
    assert_eq!(hs.len(), 1, "the erased dimension is gone and the new one is there");
    let own = current_block(&mut s, &hs[0]);
    assert_ne!(own, shared, "the new dimension has a block of its own");
    assert_eq!(contents(s.doc().unwrap(), &shared), drawn, "the reference draws what it drew");
    assert_ne!(contents(s.doc().unwrap(), &own), drawn, "the new dimension's block is its own picture");
}

/// Undoing the command that made a dimension removes its block with it; redoing brings both
/// back under the same name.
#[test]
fn undo_takes_the_block_with_the_dimension() {
    let mut s = Session::new();
    let keep = linear(&mut s, 10.0);
    let h = linear(&mut s, 20.0);
    let names = one_block_each(&mut s, &[keep.clone(), h.clone()]);
    s.undo().unwrap();
    assert!(s.doc().unwrap().entity(Handle::parse_hex(&h).unwrap()).is_none());
    assert_eq!(one_block_each(&mut s, std::slice::from_ref(&keep)), names[..1]);
    s.redo().unwrap();
    assert_eq!(one_block_each(&mut s, &[keep, h]), names);
}

/// Edits make the block again under its name: a move, a stretched definition point, a text
/// override and a style override each leave one block, with the dimension's graphics as they
/// are after the edit.
#[test]
fn an_edit_makes_the_block_again_under_its_name() {
    let mut s = Session::new();
    let h = linear(&mut s, 10.0);
    let hs = [h.clone()];
    let name = current_block(&mut s, &h);
    let handles = |s: &Session| -> Vec<Handle> { s.doc().unwrap().block(&name).unwrap().entities.iter().map(|e| e.handle).collect() };
    let (first, first_handles) = (contents(s.doc().unwrap(), &name), handles(&s));

    s.execute("move", &json!({ "handles": [h], "delta": [0, 5] })).unwrap();
    assert_eq!(one_block_each(&mut s, &hs), std::slice::from_ref(&name));
    let moved = contents(s.doc().unwrap(), &name);
    assert_ne!(moved, first, "the block kept the graphics from before the move");
    assert_eq!(handles(&s), first_handles, "the block's objects changed handles");

    let before = reported_measurement(&mut s, &h);
    s.execute("stretch", &json!({ "window": [[11, 4], [9, 6]], "delta": [5, 0] })).unwrap();
    assert_eq!(one_block_each(&mut s, &hs), std::slice::from_ref(&name));
    let (dm, _) = dimension(s.doc().unwrap(), &h);
    let after = reported_measurement(&mut s, &h);
    assert!(after > before, "the stretch did not lengthen the dimension: {before} -> {after}");
    assert!((after - dm.p13.xy().dist(dm.p14.xy())).abs() < 1e-9, "measurement {after} for {:?} .. {:?}", dm.p13, dm.p14);
    let plain = texts(s.doc().unwrap(), &name);

    s.execute("dimedit", &json!({ "handles": [h], "mode": "new", "text": "<> TYP" })).unwrap();
    assert_eq!(one_block_each(&mut s, &hs), std::slice::from_ref(&name));
    let marked = texts(s.doc().unwrap(), &name);
    assert!(marked.iter().any(|t| t.contains("TYP")) && !plain.iter().any(|t| t.contains("TYP")), "{plain:?} -> {marked:?}");

    let unscaled = contents(s.doc().unwrap(), &name);
    s.execute("dimoverride", &json!({ "handles": [h], "DIMSCALE": 2.0 })).unwrap();
    assert_eq!(one_block_each(&mut s, &hs), std::slice::from_ref(&name));
    assert_ne!(contents(s.doc().unwrap(), &name), unscaled, "the block kept the graphics from before the override");
}

/// A copy, a mirrored copy and a pasted copy of a dimension each get a block of their own; the
/// original keeps its name.
#[test]
fn a_copy_gets_a_block_of_its_own() {
    let mut s = Session::new();
    let h = linear(&mut s, 10.0);
    let name = current_block(&mut s, &h);
    let dims = |s: &Session| -> Vec<String> {
        s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Dimension(_))).map(|e| e.handle.hex()).collect()
    };
    s.execute("copy", &json!({ "handles": [h], "delta": [0, 20] })).unwrap();
    assert_eq!(dims(&s).len(), 2);
    s.execute("mirror", &json!({ "handles": [h], "p1": [-5, 0], "p2": [-5, 10] })).unwrap();
    assert_eq!(dims(&s).len(), 3);
    s.execute("copyclip", &json!({ "handles": [h] })).unwrap();
    s.execute("pasteclip", &json!({ "at": [50, 50] })).unwrap();
    let all = dims(&s);
    assert_eq!(all.len(), 4);
    one_block_each(&mut s, &all);
    assert_eq!(reported_block(&mut s, &h), Some(name));
}

/// Erasing a dimension removes its block; OOPS and undo bring the dimension back with a block.
#[test]
fn erase_takes_the_block_with_the_dimension() {
    let mut s = Session::new();
    let keep = linear(&mut s, 10.0);
    let h = linear(&mut s, 20.0);
    let both = [keep.clone(), h.clone()];
    let names = one_block_each(&mut s, &both);
    s.execute("erase", &json!({ "handles": [h] })).unwrap();
    assert_eq!(one_block_each(&mut s, std::slice::from_ref(&keep)), names[..1]);
    s.execute("oops", &json!({})).unwrap();
    one_block_each(&mut s, &both);
    s.execute("erase", &json!({ "handles": [h] })).unwrap();
    s.undo().unwrap();
    one_block_each(&mut s, &both);
}

/// A dimension that goes into a block definition takes no session block with it: inside the
/// definition it names none, and the block it had is gone. Exploding a reference to the
/// definition brings a dimension back into model space, with a block again.
#[test]
fn a_dimension_inside_a_block_definition_names_no_session_block() {
    let mut s = Session::new();
    let keep = linear(&mut s, 10.0);
    let h = linear(&mut s, 20.0);
    one_block_each(&mut s, &[keep.clone(), h.clone()]);
    s.execute("block", &json!({ "name": "PART", "base": [0, 0], "handles": [h], "keep": "delete" })).unwrap();
    let kept = one_block_each(&mut s, std::slice::from_ref(&keep));
    let d = s.doc().unwrap();
    let inside: Vec<&Dimension> = d
        .block("PART")
        .unwrap()
        .entities
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => Some(dm),
            _ => None,
        })
        .collect();
    assert_eq!(inside.len(), 1);
    assert_eq!(inside[0].block, None);
    // Saved and read back, the outer dimension still has its name.
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
    assert_eq!(dimension(&back, &keep).0.block.as_ref(), kept.first());
}

/// Dimensions read from a file keep the blocks they were read with when a command adds a
/// dimension: the new one gets a name none of them has, and a save writes one block per
/// dimension under those names.
#[test]
fn a_new_dimension_beside_dimensions_from_a_file_gets_a_free_name() {
    let mut s = Session::new();
    let read = [linear(&mut s, 10.0), linear(&mut s, 20.0)];
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    let mut s = Session::new();
    s.open_drawing(back, "read", None);
    let as_read: Vec<String> = read.iter().map(|h| reported_block(&mut s, h).expect("a dimension from the file names no block")).collect();
    let pictures: Vec<_> = as_read.iter().map(|n| contents(s.doc().unwrap(), n)).collect();
    let new = handle(&s.execute("dimlinear", &json!({ "p1": [0, 40], "p2": [30, 40], "at": [15, 43] })).unwrap());
    let name = current_block(&mut s, &new);
    assert!(!as_read.contains(&name), "the new dimension took the block {name} of a dimension from the file");
    for (h, (n, picture)) in read.iter().zip(as_read.iter().zip(&pictures)) {
        assert_eq!(reported_block(&mut s, h).as_ref(), Some(n), "a dimension from the file was given another block");
        assert_eq!(&contents(s.doc().unwrap(), n), picture, "the block {n} read from the file changed");
    }
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    let mut expected: Vec<String> = as_read.iter().cloned().chain([name]).collect();
    let mut saved = dim_blocks(&again);
    expected.sort();
    saved.sort();
    assert_eq!(saved, expected, "the file has a block no dimension names, or a dimension was renamed");
    for h in read.iter().chain([&new]) {
        assert_eq!(dimension(&again, h).0.block, dimension(s.doc().unwrap(), h).0.block, "dimension {h} was saved under another block");
    }
}

/// An annotative dimension names its block at once too, and a save writes its default scale's
/// block under that name.
#[test]
fn an_annotative_dimension_keeps_its_block_name_through_a_save() {
    let mut s = Session::new();
    s.execute("dimstyle", &json!({ "name": "Anno", "annotative": true, "current": true })).unwrap();
    let h = linear(&mut s, 10.0);
    let name = reported_block(&mut s, &h).expect("the annotative dimension reports no block");
    assert!(s.doc().unwrap().block(&name).is_some());
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    assert_eq!(dimension(&back, &h).0.block, Some(name));
}

/// The length of the line `h`.
fn length(s: &Session, h: &str) -> f64 {
    match &s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind {
        EntityKind::Line(l) => l.a.xy().dist(l.b.xy()),
        k => panic!("not a line: {k:?}"),
    }
}

/// A line from (0, 0) to (100, 0) with an associated linear dimension: (line, dimension).
fn dimensioned_line(s: &mut Session) -> (String, String) {
    let l = line(s, [0.0, 0.0], [100.0, 0.0]);
    let dm = handle(&s.execute("dimlinear", &json!({ "object": l, "at": [50, -20] })).unwrap());
    assert!((reported_measurement(s, &dm) - length(s, &l)).abs() < 1e-9);
    (l, dm)
}

/// LENGTHEN moves the end of a line an associated dimension measures: the dimension reports the
/// line's new length at once, and its block shows it.
#[test]
fn an_associated_dimension_reports_the_length_after_lengthen() {
    let mut s = Session::new();
    let (l, dm) = dimensioned_line(&mut s);
    let before = length(&s, &l);
    s.execute("lengthen", &json!({ "handle": l, "pick": [90, 0], "total": before * 0.8 })).unwrap();
    let now = length(&s, &l);
    assert!(now < before - 1.0, "the line was not shortened: {before} -> {now}");
    let reported = reported_measurement(&mut s, &dm);
    assert!((reported - now).abs() < 1e-9, "the dimension reports {reported}, the line is {now} long");
    current_block(&mut s, &dm);
}

/// TRIM cuts the end off a line an associated dimension measures: the dimension reports the
/// line's new length at once.
#[test]
fn an_associated_dimension_reports_the_length_after_trim() {
    let mut s = Session::new();
    let (l, dm) = dimensioned_line(&mut s);
    let before = length(&s, &l);
    let edge = line(&mut s, [60.0, -10.0], [60.0, 10.0]);
    s.execute("trim", &json!({ "handle": l, "pick": [90, 0], "edges": [edge] })).unwrap();
    let now = length(&s, &l);
    assert!(now < before - 1.0, "the line was not trimmed: {before} -> {now}");
    let reported = reported_measurement(&mut s, &dm);
    assert!((reported - now).abs() < 1e-9, "the dimension reports {reported}, the line is {now} long");
    current_block(&mut s, &dm);
}

/// DIMLFAC, which in paper space applies as its absolute value when negative and in model space
/// not at all, is in the measurement and the block of a new dimension, and in both again when the
/// factor changes afterwards.
#[test]
fn the_measurement_and_the_block_follow_dimlfac() {
    for (paper, factor, applied) in [(false, 3.0, 3.0), (false, -3.0, 1.0), (true, -3.0, 3.0)] {
        let mut s = Session::new();
        if paper {
            s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        }
        s.execute("dimstyle", &json!({ "name": "Factored", "DIMLFAC": factor, "current": true })).unwrap();
        let h = linear(&mut s, 25.0);
        let check = |s: &mut Session, applied: f64| {
            let what = format!("paper {paper}, applied {applied}");
            let reported = reported_measurement(s, &h);
            assert!((reported - 25.0 * applied).abs() < 1e-9, "{what}: {reported}");
            let name = reported_block(s, &h).expect("no block");
            let shown = texts(s.doc().unwrap(), &name);
            let number = format!("{}", 25.0 * applied);
            assert!(shown.iter().any(|t| t.contains(&number)), "{what}: {shown:?}");
        };
        check(&mut s, applied);
        s.execute("dimstyle", &json!({ "name": "Factored", "DIMLFAC": factor * 2.0 })).unwrap();
        check(&mut s, if applied == 1.0 { 1.0 } else { applied * 2.0 });
    }
}

/// The offset a dimension read from a file keeps for its block (group 12) is not written with a
/// block made in the session, whose graphics are already where the definition points put them.
#[test]
fn a_block_made_in_the_session_is_saved_without_an_offset() {
    let mut s = Session::new();
    let h = linear(&mut s, 10.0);
    // As a dimension read with an offset is after an edit: no block, the offset still there.
    let original = Handle::parse_hex(&h).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(original, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.block = None;
                dm.insertion_point.x = 7.0;
            }
        })
        .unwrap();
    s.execute("copy", &json!({ "handles": [h], "delta": [0, 20] })).unwrap();
    let copy = dimensions(&s).into_iter().find(|x| *x != h).expect("no copy");
    current_block(&mut s, &copy);
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    assert_eq!(dimension(&back, &copy).0.insertion_point.x, 0.0, "the block would be drawn away from its dimension");
}

#[test]
fn a_cancelled_command_records_no_step_for_a_dimension_made_during_it() {
    let mut s = Session::new();
    s.start("line").unwrap();
    linear(&mut s, 10.0);
    s.cancel();
    s.undo().unwrap();
    assert!(s.execute("entities", &json!({ "type": "Dimension" })).unwrap()["entities"].as_array().unwrap().is_empty());
}
