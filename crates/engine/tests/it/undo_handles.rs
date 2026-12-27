//! Handles across undo and redo (#4010): an undone object's handle is not given to a new one,
//! redo brings objects back with their own handles, and a separate drawing keeps its own count.

use cadcraft_engine::Session;
use cadcraft_engine::doc::Handle;
use serde_json::json;

fn handles(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().model.iter().map(|e| e.handle).collect()
}

fn line(s: &mut Session, y: f64) -> Handle {
    s.execute("line", &json!({ "points": [[0.0, y], [10.0, y]] })).unwrap();
    *handles(s).last().unwrap()
}

#[test]
fn redo_brings_an_object_back_with_its_handle() {
    let mut s = Session::new();
    let a = line(&mut s, 0.0);
    s.execute("u", &json!({})).unwrap();
    s.execute("redo", &json!({})).unwrap();
    assert_eq!(handles(&s), [a]);
    // Undone and redone again, after a new object was made and undone in between.
    s.execute("u", &json!({})).unwrap();
    let b = line(&mut s, 5.0);
    assert_ne!(b, a);
    s.execute("u", &json!({})).unwrap();
    s.execute("redo", &json!({})).unwrap();
    assert_eq!(handles(&s), [b]);
    assert_ne!(line(&mut s, 10.0), b);
}

#[test]
fn an_object_made_after_an_undo_takes_none_of_the_undone_handles() {
    let mut s = Session::new();
    let undone: Vec<Handle> = (0..3).map(|i| line(&mut s, f64::from(i))).collect();
    for _ in 0..3 {
        s.execute("u", &json!({})).unwrap();
    }
    assert!(handles(&s).is_empty());
    let new: Vec<Handle> = (0..3).map(|i| line(&mut s, f64::from(i))).collect();
    assert!(new.iter().all(|h| !undone.contains(h)), "{new:?} reuses {undone:?}");
}

#[test]
fn a_document_opened_from_a_copy_keeps_its_own_next_handle() {
    let mut s = Session::new();
    line(&mut s, 0.0);
    let copy = s.doc().unwrap().clone();
    let second = s.open_drawing(copy, "Copy", None);
    let next = s.docs[second].drawing().next_handle();
    // Work in the first drawing, undo included, moves only its own handles.
    s.active = 0;
    for y in 1..5 {
        line(&mut s, f64::from(y));
    }
    s.execute("u", &json!({})).unwrap();
    line(&mut s, 9.0);
    assert!(s.doc().unwrap().next_handle() > next);
    assert_eq!(s.docs[second].drawing().next_handle(), next);
}

#[test]
fn a_drawing_saved_after_an_undo_keeps_its_seed_above_every_handle() {
    let mut s = Session::new();
    line(&mut s, 0.0);
    line(&mut s, 1.0);
    s.execute("u", &json!({})).unwrap();
    line(&mut s, 2.0);
    let bytes = cadcraft_io::write(s.doc().unwrap(), "undo.dxf").unwrap();
    let back = cadcraft_io::read(&bytes, "undo.dxf").unwrap();
    let highest = back.model.iter().map(|e| e.handle.0).max().unwrap();
    assert!(back.handseed > highest, "seed {:X} at or below {highest:X}", back.handseed);
    assert!(back.entity(back.next_handle()).is_none());
}

#[test]
fn an_undo_at_the_top_of_the_handle_range_gives_the_top_handle_out_once() {
    // The seed one handle from the end: the line takes the top handle, and the seed goes on at
    // the bottom of the reserved band. The undo brings back the seed at the top; the next line
    // must not take the undone line's handle again.
    let mut s = Session::new();
    s.doc_mut().unwrap().handseed = u64::MAX;
    let top = line(&mut s, 0.0);
    assert_eq!(top, Handle(u64::MAX));
    s.execute("u", &json!({})).unwrap();
    assert!(handles(&s).is_empty());
    let again = line(&mut s, 1.0);
    assert_ne!(again, top);
    // And once more past an undo of the line after the wrap.
    s.execute("u", &json!({})).unwrap();
    let third = line(&mut s, 2.0);
    assert!(third != top && third != again, "{third:?} reuses {top:?} or {again:?}");
}
