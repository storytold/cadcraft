//! An AutoLISP routine whose drawing on screen changes under it, as the Block Editor opens or
//! closes: an undo step goes only on the drawing it was taken from (#5376, #5378).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Block, Drawing, EntityKind, Handle};
use serde_json::json;

fn lines(d: &Drawing) -> usize {
    d.model.len()
}

fn shown(s: &Session) -> Drawing {
    s.doc().unwrap().clone()
}

fn steps(s: &Session) -> (usize, usize) {
    let st = s.state().unwrap();
    (st.undo.len(), st.redo.len())
}

fn in_editor(s: &Session) -> bool {
    s.state().unwrap().block_editor().is_some()
}

/// Block "Door" (one line) with one reference, a line beside it, and a second line that is undone,
/// so the drawing has both an Undo and a Redo.
fn host() -> Session {
    let mut s = Session::new();
    let l = s.execute("line", &json!({ "points": [[10, 10], [12, 10]] })).unwrap()["handles"][0].clone();
    s.execute("block", &json!({ "name": "Door", "base": [10, 10], "handles": [l] })).unwrap();
    s.execute("line", &json!({ "points": [[0, 20], [5, 20]] })).unwrap();
    s.execute("line", &json!({ "points": [[0, 30], [5, 30]] })).unwrap();
    s.execute("undo", &json!({})).unwrap();
    s
}

/// The drawing outside the editor is `before`, with its Undo and Redo as they were, and both still
/// move within that drawing.
fn assert_untouched(s: &mut Session, before: &Drawing, history: (usize, usize)) {
    assert!(!in_editor(s) && !s.lisp_running());
    assert_eq!(shown(s), *before);
    assert_eq!(steps(s), history, "(undo, redo)");
    s.execute("redo", &json!({})).unwrap();
    assert_eq!(lines(&shown(s)), lines(before) + 1);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(shown(s), *before);
}

/// A routine paused in LINE in the Block Editor, after it drew a line there.
fn paused_in_editor(s: &mut Session, routine: &str) {
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.cmdline(routine).unwrap();
    assert!(s.lisp_running() && s.prompting());
}

const DRAW_THEN_PAUSE: &str = r#"(progn (command "_.LINE" "0,1" "1,1" "") (command "_.LINE" pause pause ""))"#;

#[test]
fn esc_after_bclose_leaves_the_drawing_its_own_undo_and_redo() {
    let mut s = host();
    let (before, history) = (shown(&s), steps(&s));
    paused_in_editor(&mut s, DRAW_THEN_PAUSE);
    s.execute("bclose", &json!({ "save": false })).unwrap();
    s.cancel();
    assert_untouched(&mut s, &before, history);
}

#[test]
fn enter_after_bclose_leaves_the_drawing_its_own_undo_and_redo() {
    let mut s = host();
    let (before, history) = (shown(&s), steps(&s));
    paused_in_editor(&mut s, DRAW_THEN_PAUSE);
    s.execute("bclose", &json!({ "save": false })).unwrap();
    s.cmdline("").unwrap();
    s.cancel();
    assert_untouched(&mut s, &before, history);
}

#[test]
fn a_nested_routine_leaves_the_drawing_its_own_undo_and_redo() {
    let mut s = host();
    let (before, history) = (shown(&s), steps(&s));
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.cmdline(r#"(progn (defun inner () (command "_.LINE" pause pause "")) (defun outer () (command "_.LINE" "0,1" "1,1" "") (inner)))"#).unwrap();
    s.cmdline("(outer)").unwrap();
    s.execute("bclose", &json!({ "save": false })).unwrap();
    s.cancel();
    assert_untouched(&mut s, &before, history);
}

/// The routine goes on after BCLOSE: what it draws then is one step of the drawing that came back,
/// whether it began in the editor.
#[test]
fn what_is_drawn_after_bclose_is_one_step_of_the_drawing_that_came_back() {
    let mut s = host();
    let before = shown(&s);
    let undo = steps(&s).0;
    paused_in_editor(&mut s, DRAW_THEN_PAUSE);
    s.execute("bclose", &json!({ "save": false })).unwrap();
    for point in ["0,40", "5,40", ""] {
        s.cmdline(point).unwrap();
    }
    s.cancel();
    assert_eq!(lines(&shown(&s)), lines(&before) + 1);
    assert_eq!(steps(&s), (undo + 1, 0));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(shown(&s), before);
}

#[test]
fn a_routine_that_closes_the_editor_itself_records_only_what_it_drew_outside() {
    let mut s = host();
    let before = shown(&s);
    let undo = steps(&s).0;
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.cmdline(r#"(progn (command "_.LINE" "0,1" "1,1" "") (command "_.BCLOSE" "_N") (command "_.LINE" "0,40" "5,40" ""))"#).unwrap();
    assert!(!s.lisp_running() && !in_editor(&s));
    assert_eq!(steps(&s), (undo + 1, 0));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(shown(&s), before);
}

/// U inside the routine must not bring the editor's drawing into the one that came back.
#[test]
fn u_after_bclose_inside_the_routine_does_not_bring_back_the_editors_drawing() {
    let mut s = host();
    let before = shown(&s);
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.cmdline(r#"(progn (command "_.LINE" "0,1" "1,1" "") (command "_.BCLOSE" "_N") (command "_.U"))"#).unwrap();
    // U went to the step of the drawing itself, the line at y = 20: the reference is left, and
    // none of the editor's lines.
    let left: Vec<_> = shown(&s).model.iter().map(|e| e.kind.clone()).collect();
    assert!(matches!(&left[..], [EntityKind::Insert(_)]), "{left:?}");
    assert_eq!(left.len() + 1, lines(&before));
}

/// A LINE that began in the editor and takes its points after BCLOSE: U inside the routine takes
/// back what it drew on the drawing that came back, and nothing of the editor's.
#[test]
fn u_takes_back_a_command_that_went_on_after_bclose() {
    let mut s = host();
    let before = shown(&s);
    paused_in_editor(&mut s, r#"(progn (command "_.LINE" pause pause "") (command "_.U"))"#);
    s.execute("bclose", &json!({ "save": false })).unwrap();
    s.cmdline("0,40").unwrap();
    s.cmdline("5,40").unwrap();
    assert!(!s.lisp_running());
    assert_eq!(shown(&s), before);
}

/// The same LINE ended with nothing drawn has no step: U goes on to the drawing's own.
#[test]
fn a_command_that_drew_nothing_after_bclose_is_no_step_for_u() {
    let mut s = host();
    let before = shown(&s);
    paused_in_editor(&mut s, r#"(progn (command "_.LINE" pause) (command "") (command "_.U"))"#);
    s.execute("bclose", &json!({ "save": false })).unwrap();
    s.cmdline("0,40").unwrap();
    assert!(!s.lisp_running());
    assert_eq!(lines(&shown(&s)), lines(&before) - 1);
}

#[test]
fn bclose_with_saving_keeps_the_save_as_the_drawings_step() {
    let mut s = host();
    let before = shown(&s);
    let undo = steps(&s).0;
    paused_in_editor(&mut s, DRAW_THEN_PAUSE);
    s.execute("bclose", &json!({})).unwrap();
    let saved = shown(&s);
    s.cancel();
    assert_eq!(shown(&s), saved);
    assert_eq!(saved.block("Door").unwrap().entities.len(), 2);
    assert_eq!(steps(&s), (undo + 1, 0));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(shown(&s), before);
}

/// Begun on the drawing, ended in the editor: the editor's Undo gets the editor's drawing, and
/// what the routine drew before BEDIT is a step of the drawing behind it.
#[test]
fn a_routine_that_opens_the_editor_gives_each_drawing_its_own_step() {
    let mut s = host();
    let before = shown(&s);
    let undo = steps(&s).0;
    s.cmdline(r#"(progn (command "_.LINE" "0,40" "5,40" "") (command "_.BEDIT" "Door") (command "_.LINE" "0,1" "1,1" ""))"#).unwrap();
    assert!(!s.lisp_running() && in_editor(&s));
    assert_eq!(lines(&shown(&s)), 2);
    assert_eq!(steps(&s), (1, 0));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(lines(&shown(&s)), 1, "the editor's Undo gives back the editor's drawing");
    s.execute("bclose", &json!({ "save": false })).unwrap();
    assert_eq!(lines(&shown(&s)), lines(&before) + 1);
    assert_eq!(steps(&s), (undo + 1, 0));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(shown(&s), before);
}

#[test]
fn a_routine_that_only_opens_the_editor_leaves_both_histories() {
    let mut s = host();
    let (before, history) = (shown(&s), steps(&s));
    s.cmdline(r#"(command "_.BEDIT" "Door")"#).unwrap();
    assert!(in_editor(&s));
    assert_eq!(steps(&s), (0, 0));
    s.execute("bclose", &json!({ "save": false })).unwrap();
    assert_untouched(&mut s, &before, history);
}

#[test]
fn a_routine_that_opens_and_closes_the_editor_is_still_one_step() {
    let mut s = host();
    let before = shown(&s);
    let undo = steps(&s).0;
    s.cmdline(concat!(
        r#"(progn (command "_.LINE" "0,40" "5,40" "") (command "_.BEDIT" "Door") (command "_.LINE" "0,1" "1,1" "")"#,
        r#" (command "_.BCLOSE" "_N") (command "_.LINE" "0,50" "5,50" ""))"#,
    ))
    .unwrap();
    assert!(!s.lisp_running() && !in_editor(&s));
    assert_eq!(steps(&s), (undo + 1, 0));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(shown(&s), before);
}

/// The routine that stays on the drawing it began in.
#[test]
fn a_routine_that_stays_on_its_drawing_is_one_step() {
    let mut s = host();
    let before = shown(&s);
    let undo = steps(&s).0;
    s.cmdline(DRAW_THEN_PAUSE).unwrap();
    s.cancel();
    assert_eq!(lines(&shown(&s)), lines(&before) + 1);
    assert_eq!(steps(&s), (undo + 1, 0));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(shown(&s), before);
}

const HOST_LINE_THEN_EDITOR: &str = r#"(command "_.LINE" "0,40" "5,40" "") (command "_.BEDIT" "Door") (command "_.LINE" "0,1" "1,1" "")"#;

fn door_lines(s: &Session) -> usize {
    s.doc().unwrap().block("Door").unwrap().entities.len()
}

/// Undo takes back the save first, then what the routine drew before it.
fn assert_save_then_line(s: &mut Session, before: &Drawing, undo: usize) {
    assert!(!in_editor(s) && !s.lisp_running());
    assert_eq!((lines(&shown(s)), door_lines(s)), (lines(before) + 1, 2));
    assert_eq!(steps(s), (undo + 2, 0));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!((lines(&shown(s)), door_lines(s)), (lines(before) + 1, 1));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(shown(s), *before);
}

#[test]
fn a_save_in_the_editor_comes_after_what_the_routine_drew_before_it() {
    let mut s = host();
    let (before, undo) = (shown(&s), steps(&s).0);
    s.cmdline(&format!(r#"(progn {HOST_LINE_THEN_EDITOR} (command "_.BSAVE"))"#)).unwrap();
    s.execute("bclose", &json!({ "save": false })).unwrap();
    assert_save_then_line(&mut s, &before, undo);
}

#[test]
fn a_save_on_bclose_comes_after_what_the_routine_drew_before_it() {
    let mut s = host();
    let (before, undo) = (shown(&s), steps(&s).0);
    s.cmdline(&format!(r#"(progn {HOST_LINE_THEN_EDITOR} (command "_.BCLOSE" "_Y"))"#)).unwrap();
    assert_save_then_line(&mut s, &before, undo);
}

#[test]
fn u_after_a_save_takes_back_the_save_first() {
    let mut s = host();
    let before = shown(&s);
    s.cmdline(&format!(r#"(progn {HOST_LINE_THEN_EDITOR} (command "_.BCLOSE" "_Y") (command "_.U"))"#)).unwrap();
    assert_eq!((lines(&shown(&s)), door_lines(&s)), (lines(&before) + 1, 1));
}

#[test]
fn redo_after_a_save_does_not_bring_back_the_drawing_from_before_it() {
    let mut s = host();
    let before = shown(&s);
    s.cmdline(concat!(
        r#"(progn (command "_.LINE" "0,40" "5,40" "") (command "_.U") (command "_.BEDIT" "Door")"#,
        r#" (command "_.LINE" "0,1" "1,1" "") (command "_.BCLOSE" "_Y") (command "_.REDO"))"#,
    ))
    .unwrap();
    assert_eq!((lines(&shown(&s)), door_lines(&s)), (lines(&before), 2));
}

#[test]
fn redo_after_closing_without_saving_still_brings_back_the_routines_line() {
    let mut s = host();
    let before = shown(&s);
    s.cmdline(concat!(
        r#"(progn (command "_.LINE" "0,40" "5,40" "") (command "_.U") (command "_.BEDIT" "Door")"#,
        r#" (command "_.BCLOSE") (command "_.REDO"))"#,
    ))
    .unwrap();
    assert_eq!(lines(&shown(&s)), lines(&before) + 1);
}

/// A LINE paused in the editor the routine opened, ended on the drawing: U takes back that LINE
/// alone.
#[test]
fn u_takes_back_only_the_command_that_went_on_after_the_routines_bedit() {
    let mut s = host();
    let before = shown(&s);
    s.cmdline(concat!(
        r#"(progn (command "_.LINE" "0,40" "5,40" "") (command "_.BEDIT" "Door")"#,
        r#" (command "_.LINE" pause pause "") (command "_.U"))"#,
    ))
    .unwrap();
    s.execute("bclose", &json!({ "save": false })).unwrap();
    s.cmdline("0,50").unwrap();
    s.cmdline("5,50").unwrap();
    assert!(!s.lisp_running());
    assert_eq!(lines(&shown(&s)), lines(&before) + 1);
}

#[test]
fn u_takes_back_only_that_command_after_a_second_bedit() {
    let mut s = host();
    let before = shown(&s);
    paused_in_editor(
        &mut s,
        concat!(
            r#"(progn (command "_.BCLOSE") (command "_.LINE" "0,40" "5,40" "") (command "_.BEDIT" "Door")"#,
            r#" (command "_.LINE" pause pause "") (command "_.U"))"#,
        ),
    );
    s.execute("bclose", &json!({ "save": false })).unwrap();
    s.cmdline("0,50").unwrap();
    s.cmdline("5,50").unwrap();
    assert!(!s.lisp_running());
    assert_eq!(lines(&shown(&s)), lines(&before) + 1);
}

#[test]
fn a_save_with_nothing_drawn_before_it_is_the_only_step() {
    let mut s = host();
    let (before, undo) = (shown(&s), steps(&s).0);
    s.cmdline(r#"(progn (command "_.BEDIT" "Door") (command "_.LINE" "0,1" "1,1" "") (command "_.BCLOSE" "_Y"))"#).unwrap();
    assert_eq!(steps(&s), (undo + 1, 0));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(shown(&s), before);
}

/// A drawing with block "Door" and an associative hatch in a rectangle; returns the rectangle's
/// and the hatch's handles.
fn hatched() -> (Session, String, String) {
    let mut s = host();
    let r = s.execute("rectang", &json!({ "p1": [100, 100], "p2": [110, 110] })).unwrap()["handle"].as_str().unwrap().to_string();
    let r2 = s.execute("hatch", &json!({ "points": [[105, 105]], "pattern": "ANSI31", "associative": true })).unwrap();
    let h = r2["handle"].as_str().unwrap().to_string();
    assert!(linked(&s, &h));
    (s, r, h)
}

fn linked(s: &Session, hatch: &str) -> bool {
    let e = s.doc().unwrap().entity(Handle::parse_hex(hatch).unwrap()).unwrap();
    let EntityKind::Hatch(h) = &e.kind else { panic!("not a hatch") };
    h.loops.iter().any(|l| !l.sources.is_empty())
}

/// `entdel` of a hatch's boundary, then a save in the Block Editor: the hatch lets go of it in the
/// step before the save's.
fn assert_unlinked_under_the_save(after_save: &str) {
    let (mut s, boundary, hatch) = hatched();
    let before = shown(&s);
    s.cmdline(&format!(r#"(progn (entdel (handent "{boundary}")) (command "_.BEDIT" "Door") (command "_.LINE" "0,1" "1,1" "") {after_save})"#))
        .unwrap();
    assert!(!s.lisp_running());
    if in_editor(&s) {
        s.execute("bclose", &json!({ "save": false })).unwrap();
    }
    assert!(!linked(&s, &hatch), "after the routine");
    s.execute("undo", &json!({})).unwrap();
    assert!(!linked(&s, &hatch), "the save taken back");
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(shown(&s), before);
}

#[test]
fn a_boundary_deleted_before_bsave_leaves_its_hatch_when_the_routine_ends_in_the_editor() {
    assert_unlinked_under_the_save(r#"(command "_.BSAVE")"#);
}

#[test]
fn a_boundary_deleted_before_a_save_on_bclose_leaves_its_hatch() {
    assert_unlinked_under_the_save(r#"(command "_.BCLOSE" "_Y")"#);
}

/// A BEDIT that is refused opens no editor, so a hatch keeps the boundary the routine has deleted
/// and may still bring back.
#[test]
fn a_refused_bedit_leaves_a_deleted_boundary_with_its_hatch() {
    for refused in ["Nope", "Outside", "*U1"] {
        let (mut s, boundary, hatch) = hatched();
        let d = s.doc_mut().unwrap();
        let mut xref = Block::new("Outside");
        xref.xref_path = Some("outside.dxf".into());
        d.blocks.insert("Outside".into(), Arc::new(xref));
        d.blocks.insert("*U1".into(), Arc::new(Block::new("*U1")));
        s.cmdline(&format!(r#"(progn (setq e (handent "{boundary}")) (entdel e) (getpoint) (entdel e))"#)).unwrap();
        assert!(s.lisp_running());
        assert!(s.execute("bedit", &json!({ "name": refused })).is_err(), "{refused}");
        assert!(linked(&s, &hatch), "{refused}: after the refused BEDIT");
        s.cmdline("0,0").unwrap();
        assert!(!s.lisp_running() && !in_editor(&s));
        assert!(linked(&s, &hatch), "{refused}: with the boundary back");
    }
}
