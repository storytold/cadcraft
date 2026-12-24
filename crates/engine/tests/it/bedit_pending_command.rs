//! A command typed at the command line and waiting at a prompt ends when the Block Editor opens,
//! switches or closes, as starting another command ends it. Otherwise it ends later in the other
//! drawing, and its start snapshot (a drawing of the first one) lands on the second one's Undo
//! stack: one Undo then replaces a drawing with the other.
use cadcraft_doc::Handle;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::color::Color;
use cadcraft_engine::doc::{Block, Entity, EntityKind, Insert};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::lisp::value::to_text;
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v.as_str().unwrap()).unwrap()
}

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Handle {
    let h = handle(&s.execute("line", &json!({ "points": [a, b] })).unwrap()["handles"][0]);
    s.set_selection(Vec::new());
    h
}

/// A drawing with block `Door` (and `Leaf`) and nothing selected.
fn host() -> Session {
    let mut s = Session::new();
    for (name, y) in [("Door", 10.0), ("Leaf", 30.0)] {
        let l = line(&mut s, [10.0, y], [12.0, y]);
        s.execute("block", &json!({ "name": name, "base": [10.0, y], "handles": [l.hex()] })).unwrap();
    }
    s.set_selection(Vec::new());
    s
}

fn undo_len(s: &Session) -> usize {
    s.state().unwrap().undo.len()
}

fn model_len(s: &Session) -> usize {
    s.doc().unwrap().model.iter().count()
}

fn in_editor(s: &Session) -> bool {
    s.state().unwrap().block_edit.is_some()
}

/// COPY typed on `h`, waiting at its base-point prompt.
fn copy_waiting(s: &mut Session, h: Handle) {
    s.start("copy").unwrap();
    s.input(Input::Pick(vec![h])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(s.running.is_some(), "COPY waits for its base point: {}", s.prompt_text());
}

/// Door open in the editor, with a line of its own that is not in the host drawing.
fn editor_with_line(s: &mut Session) -> Handle {
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    let e = line(s, [0.0, 50.0], [10.0, 50.0]);
    s.doc_mut().unwrap().modify_entity(e, |x| x.common.color = Color::Index(1)).unwrap();
    e
}

#[test]
fn bclose_ends_a_typed_command_and_leaves_the_host_undo_stack_alone() {
    let mut s = host();
    let (host_undo, host_model) = (undo_len(&s), model_len(&s));
    let e = editor_with_line(&mut s);
    copy_waiting(&mut s, e);

    s.execute("bclose", &json!({ "save": false })).unwrap();

    assert!(s.running.is_none(), "the command waiting in the editor ended with the editor");
    assert!(!in_editor(&s));
    // The command made nothing, so the host drawing has no new step.
    assert_eq!(undo_len(&s), host_undo);
    assert_eq!(model_len(&s), host_model);
    // Typed input after it goes to the command line, not to the dead command.
    s.input(Input::Point(Vec2::new(0.0, 0.0))).ok();
    assert_eq!(undo_len(&s), host_undo, "input after BCLOSE does not finish the old command in the host");
    // Undo takes back the host's own last step, and never brings the editor's line in.
    s.undo().unwrap();
    assert!(s.doc().unwrap().entity(e).is_none(), "the editor's line never reaches the host");
    assert!(s.doc().unwrap().model.iter().all(|x| x.common.color != Color::Index(1)));
}

#[test]
fn bclose_with_save_ends_a_typed_command_before_saving() {
    let mut s = host();
    let host_undo = undo_len(&s);
    let e = editor_with_line(&mut s);
    copy_waiting(&mut s, e);

    s.execute("bclose", &json!({ "save": true })).unwrap();

    assert!(s.running.is_none());
    assert!(!in_editor(&s));
    // One step for the save, none for the cancelled command.
    assert_eq!(undo_len(&s), host_undo + 1);
    let door = s.doc().unwrap().block("Door").unwrap();
    assert_eq!(door.entities.iter().count(), 2, "the block has its own line and the one drawn in the editor");
}

#[test]
fn a_command_that_changed_the_editor_before_bclose_keeps_its_work_in_the_editor_only() {
    let mut s = host();
    let host_undo = undo_len(&s);
    let e = editor_with_line(&mut s);
    // COPY with a base and a first destination: a copy exists, the command still waits (Multiple).
    copy_waiting(&mut s, e);
    s.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
    s.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
    assert!(s.running.is_some(), "COPY waits for the next destination");
    let editor_model = model_len(&s);

    s.execute("bclose", &json!({ "save": false })).unwrap();

    assert!(s.running.is_none());
    assert_eq!(undo_len(&s), host_undo, "the copy was made in the editor and went with it");
    assert!(editor_model > model_len(&s), "the host does not have the editor's objects");
}

#[test]
fn bedit_ends_a_typed_command_waiting_in_the_host() {
    let mut s = host();
    let l = line(&mut s, [0.0, 0.0], [5.0, 0.0]);
    copy_waiting(&mut s, l);
    let host_undo = undo_len(&s);

    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    assert!(s.running.is_none(), "the host's command ended when the editor opened");
    assert!(in_editor(&s));
    assert_eq!(undo_len(&s), 0, "the editor starts with an empty history");
    // The host's history was not touched either (the command made nothing).
    s.execute("bclose", &json!({ "save": false })).unwrap();
    assert_eq!(undo_len(&s), host_undo);
}

#[test]
fn bedit_switching_to_another_block_ends_a_typed_command() {
    let mut s = host();
    let host_undo = undo_len(&s);
    let e = editor_with_line(&mut s);
    copy_waiting(&mut s, e);

    s.execute("bedit", &json!({ "name": "Leaf", "save": false })).unwrap();

    assert!(s.running.is_none());
    assert_eq!(s.state().unwrap().block_editor(), Some("Leaf"));
    assert_eq!(undo_len(&s), 0);
    s.execute("bclose", &json!({ "save": false })).unwrap();
    assert_eq!(undo_len(&s), host_undo);
}

#[test]
fn a_transparent_command_inside_a_typed_one_ends_with_it() {
    let mut s = host();
    let host_undo = undo_len(&s);
    let e = editor_with_line(&mut s);
    copy_waiting(&mut s, e);
    s.start("'pan").unwrap();
    assert!(s.suspended.is_some(), "COPY is suspended under the transparent command");

    s.execute("bclose", &json!({ "save": false })).unwrap();

    assert!(s.running.is_none() && s.suspended.is_none(), "both commands ended");
    assert_eq!(undo_len(&s), host_undo);
}

#[test]
fn bedit_on_the_block_already_open_leaves_a_waiting_command_running() {
    let mut s = host();
    let e = editor_with_line(&mut s);
    copy_waiting(&mut s, e);

    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    assert!(in_editor(&s));
    assert!(s.running.is_some(), "nothing changed, so the command keeps waiting");
}

/// `TAG` and `tag` are two blocks, so going from one to the other swaps the drawing.
#[test]
fn switching_to_the_other_spelling_ends_a_typed_command() {
    for (from, to) in [("TAG", "tag"), ("tag", "TAG")] {
        let mut s = host();
        for name in ["TAG", "tag"] {
            s.doc_mut().unwrap().blocks.insert(name.into(), std::sync::Arc::new(Block::new(name)));
        }
        s.execute("bedit", &json!({ "name": from })).unwrap();
        let e = line(&mut s, [0.0, 50.0], [10.0, 50.0]);
        copy_waiting(&mut s, e);

        s.execute("bedit", &json!({ "name": to, "save": false })).unwrap();

        assert!(s.running.is_none(), "{from} to {to}");
        assert_eq!(s.state().unwrap().block_editor(), Some(to));
        assert_eq!(undo_len(&s), 0, "{from} to {to}");
    }
}

#[test]
fn bclose_ends_a_lisp_routine_waiting_for_input() {
    let mut s = host();
    let host_undo = undo_len(&s);
    editor_with_line(&mut s);
    s.lisp_eval("(getpoint \"pick: \")", false, false, Vec::new()).unwrap();
    assert!(s.lisp_running() && s.running.is_none(), "a routine waits at getpoint with no command under it");

    s.execute("bclose", &json!({ "save": false })).unwrap();

    assert!(!s.lisp_running(), "the routine ended with the editor");
    assert_eq!(undo_len(&s), host_undo);
}

/// A routine started in the current drawing whose `*error*` handler also waits for input: one
/// cancel starts the handler, a second ends it, as two Esc do.
fn routine_with_waiting_handler(s: &mut Session) {
    s.lisp_eval("(defun *error* (m) (getint \"again: \"))", false, false, Vec::new()).unwrap();
    s.lisp_eval("(getint \"n: \")", false, false, Vec::new()).unwrap();
    assert!(s.lisp_running() && s.running.is_none(), "the routine waits at getint");
}

#[test]
fn bclose_ends_a_routine_whose_error_handler_waits() {
    let mut s = host();
    let host_undo = undo_len(&s);
    editor_with_line(&mut s);
    routine_with_waiting_handler(&mut s);

    s.execute("bclose", &json!({ "save": false })).unwrap();

    assert!(!s.lisp_running(), "the routine and its handler ended before the host came back");
    assert_eq!(undo_len(&s), host_undo);
    // Esc afterwards has nothing left to end in the host.
    s.cancel();
    assert_eq!(undo_len(&s), host_undo);
}

#[test]
fn bedit_ends_a_routine_whose_error_handler_waits() {
    let mut s = host();
    routine_with_waiting_handler(&mut s);

    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    assert!(!s.lisp_running(), "the routine and its handler ended before the editor opened");
    assert_eq!(undo_len(&s), 0);
    s.cancel();
    assert_eq!(undo_len(&s), 0, "Esc in the editor pushes nothing from the host");
}

#[test]
fn a_handler_that_changes_the_editor_makes_the_transition_refuse() {
    let mut s = host();
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.lisp_eval("(defun *error* (m) (command \"_.bedit\" \"Leaf\"))", false, false, Vec::new()).unwrap();
    s.lisp_eval("(getint \"n: \")", false, false, Vec::new()).unwrap();
    assert!(s.lisp_running());

    let r = s.execute("bclose", &json!({ "save": true }));

    assert!(r.is_err(), "the close was meant for Door, and the editor is on another block now");
    assert_eq!(s.state().unwrap().block_editor(), Some("Leaf"));
    assert_eq!(undo_len(&s), 0, "the routine's start snapshot is a drawing of Door: not a step of Leaf's history");
    let leaf = s.doc().unwrap().model.handles();
    s.undo().ok();
    assert_eq!(s.doc().unwrap().model.handles(), leaf, "Undo in Leaf never installs Door's contents");
    assert_eq!(s.state().unwrap().block_editor(), Some("Leaf"));
}

#[test]
fn a_switch_refused_for_unsaved_changes_keeps_the_waiting_command() {
    let mut s = host();
    let e = editor_with_line(&mut s);
    copy_waiting(&mut s, e);
    // The editor has changes not saved (the line), and the request gives no save choice.
    assert!(s.state().unwrap().block_unsaved());

    assert!(s.execute("bedit", &json!({ "name": "Leaf" })).is_err());

    assert!(s.running.is_some(), "the refusal changed nothing, so COPY still waits");
    assert_eq!(s.state().unwrap().block_editor(), Some("Door"));
}

#[test]
fn a_routine_paused_in_bedit_is_not_cancelled_by_it() {
    let mut s = host();
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.lisp_eval("(progn (command \"_.bedit\" pause) (setq done 1))", false, false, Vec::new()).unwrap();
    assert!(s.running.is_some() && s.lisp_running(), "BEDIT waits for the block name the routine pauses for");

    s.input(Input::Text("Leaf".into())).unwrap();

    assert_eq!(s.state().unwrap().block_editor(), Some("Leaf"));
    assert_eq!(to_text(&s.lisp_var("DONE"), true), "1", "the routine went on after BEDIT");
    assert_eq!(undo_len(&s), 0, "the routine started in Door: its snapshot is not a step of Leaf's history");
}

/// A routine that switches the editor itself and goes on: its start snapshot is a drawing of the
/// first editor, and Undo in the second never brings that drawing in.
#[test]
fn a_routine_that_switches_the_editor_leaves_the_new_history_alone() {
    let mut s = host();
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.lisp_eval("(progn (command \"_.bedit\" \"Leaf\") (setq done 1))", false, false, Vec::new()).unwrap();
    assert_eq!(to_text(&s.lisp_var("DONE"), true), "1");
    assert_eq!(s.state().unwrap().block_editor(), Some("Leaf"));
    assert_eq!(undo_len(&s), 0);
    let leaf = s.doc().unwrap().model.handles();

    s.undo().ok();

    assert_eq!(s.state().unwrap().block_editor(), Some("Leaf"));
    assert_eq!(s.doc().unwrap().model.handles(), leaf, "Leaf keeps its own contents");
}

/// The same for BCLOSE: the host's history gets no step from a routine started in the editor.
#[test]
fn a_routine_that_closes_the_editor_leaves_the_host_history_alone() {
    let mut s = host();
    let host_undo = undo_len(&s);
    let host_model = s.doc().unwrap().model.handles();
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.lisp_eval("(progn (command \"_.bclose\") (setq done 1))", false, false, Vec::new()).unwrap();
    assert_eq!(to_text(&s.lisp_var("DONE"), true), "1");
    assert!(!in_editor(&s));
    assert_eq!(undo_len(&s), host_undo, "no step in the host from a routine that ran in the editor");
    assert_eq!(s.doc().unwrap().model.handles(), host_model);
}

/// A routine that closes the editor and goes on erasing in the host: the hatch that had the
/// erased object as an island fills it, as when the routine never left the host.
#[test]
fn a_routine_erasing_after_bclose_still_refills_the_host_hatch() {
    let mut s = Session::new();
    s.cmdline(
        r#"(progn (setvar "HPASSOC" 1)
        (command "_.PLINE" '(0 0) '(6 0) '(6 6) '(0 6) "_Close") (setq outer (entlast))
        (command "_.PLINE" '(2 2) '(4 2) '(4 4) '(2 4) "_Close") (setq island (entlast))
        (command "_.HATCH" "_u" "45" 1 "_n" (ssadd island (ssadd outer)) ""))"#,
    )
    .unwrap();
    let l = line(&mut s, [20.0, 20.0], [22.0, 20.0]);
    s.execute("block", &json!({ "name": "Door", "base": [20.0, 20.0], "handles": [l.hex()] })).unwrap();
    s.set_selection(Vec::new());
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    s.lisp_eval("(progn (command \"_.bclose\") (entdel island))", false, false, Vec::new()).unwrap();

    assert!(!in_editor(&s));
    let drawing = s.doc().unwrap();
    let loops = drawing
        .model
        .iter()
        .find_map(|e| match &e.kind {
            cadcraft_engine::doc::EntityKind::Hatch(h) => Some(h.loops.len()),
            _ => None,
        })
        .unwrap();
    assert_eq!(loops, 1, "the erased island now fills");
}

/// The refill made when such a routine ends changes the drawing, so the revision moves with it
/// (what is cached by revision would otherwise stay stale).
#[test]
fn the_hatch_refill_after_the_editor_closed_moves_the_revision() {
    let mut s = Session::new();
    s.cmdline(
        r#"(progn (setvar "HPASSOC" 1)
        (command "_.PLINE" '(0 0) '(6 0) '(6 6) '(0 6) "_Close") (setq outer (entlast))
        (command "_.PLINE" '(2 2) '(4 2) '(4 4) '(2 4) "_Close") (setq island (entlast))
        (command "_.HATCH" "_u" "45" 1 "_n" (ssadd island (ssadd outer)) ""))"#,
    )
    .unwrap();
    let l = line(&mut s, [20.0, 20.0], [22.0, 20.0]);
    s.execute("block", &json!({ "name": "Door", "base": [20.0, 20.0], "handles": [l.hex()] })).unwrap();
    s.set_selection(Vec::new());
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.lisp_eval("(progn (command \"_.bclose\") (entdel island) (getint \"n: \"))", false, false, Vec::new()).unwrap();
    assert!(s.lisp_running() && !in_editor(&s));
    let before = s.state().unwrap().revision;

    s.cmdline("5").unwrap();

    assert!(!s.lisp_running());
    assert_ne!(s.state().unwrap().revision, before, "the refill changed the drawing");
}

/// A `bedit` that is refused changes nothing: the command keeps waiting.
#[test]
fn bedit_on_a_missing_block_leaves_a_waiting_command_running() {
    let mut s = host();
    let h = line(&mut s, [0.0, 70.0], [5.0, 70.0]);
    copy_waiting(&mut s, h);

    let e = s.execute("bedit", &json!({ "name": "Nope" })).unwrap_err();

    assert!(e.to_string().contains("not found"), "{e}");
    assert!(s.running.is_some(), "COPY still waits");
    assert!(!in_editor(&s));
}

/// A save that would be refused is refused before anything ends.
#[test]
fn a_refused_save_leaves_a_waiting_command_running() {
    let mut s = host();
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    let e = line(&mut s, [0.0, 50.0], [10.0, 50.0]);
    let d = s.doc_mut().unwrap();
    let h = d.new_handle();
    let insert = Insert {
        block: "Door".into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: vec![],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    d.model.push(Entity::new(h, EntityKind::Insert(insert)));
    copy_waiting(&mut s, e);

    for (id, params) in [("bclose", json!({})), ("bedit", json!({ "name": "Leaf", "save": true }))] {
        let err = s.execute(id, &params).unwrap_err();
        assert!(err.to_string().contains("reference to itself"), "{id}: {err}");
        assert!(s.running.is_some(), "{id}: COPY still waits");
        assert_eq!(s.state().unwrap().block_editor(), Some("Door"), "{id}");
    }
}

/// Redo is cleared by an edit made in the drawing, also when the routine that was running when
/// the editor closed no longer groups it.
#[test]
fn an_edit_after_a_routine_closed_the_editor_clears_redo_and_is_its_own_step() {
    let mut s = host();
    line(&mut s, [0.0, 70.0], [5.0, 70.0]);
    s.undo().unwrap();
    assert_eq!(s.state().unwrap().redo.len(), 1, "the undone line can be redone");
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.lisp_eval("(progn (command \"_.bclose\") (getint \"n: \"))", false, false, Vec::new()).unwrap();
    assert!(s.lisp_running() && !in_editor(&s));
    let host_undo = undo_len(&s);

    s.execute("line", &json!({ "points": [[0.0, 80.0], [5.0, 80.0]] })).unwrap();
    s.cancel();

    assert!(!s.lisp_running());
    assert_eq!(s.state().unwrap().redo.len(), 0, "a new edit ends what Redo could bring back");
    assert_eq!(undo_len(&s), host_undo + 1, "the line is its own undo step");
}

/// A routine that closes the editor and then erases directly (no command, so no step): the
/// edit ends what Redo could bring back, or Redo restores a drawing from before the erasure.
#[test]
fn a_direct_erase_after_a_routine_closed_the_editor_clears_redo() {
    let mut s = Session::new();
    s.cmdline(r#"(progn (command "_.PLINE" '(0 0) '(6 0) '(6 6) '(0 6) "_Close") (setq victim (entlast)))"#).unwrap();
    let l = line(&mut s, [20.0, 20.0], [22.0, 20.0]);
    s.execute("block", &json!({ "name": "Door", "base": [20.0, 20.0], "handles": [l.hex()] })).unwrap();
    line(&mut s, [0.0, 90.0], [5.0, 90.0]);
    s.undo().unwrap();
    assert_eq!(s.state().unwrap().redo.len(), 1);
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    s.lisp_eval("(progn (command \"_.bclose\") (entdel victim))", false, false, Vec::new()).unwrap();

    assert!(!in_editor(&s));
    assert_eq!(s.state().unwrap().redo.len(), 0, "a direct edit of the host ends its Redo");
}

/// An `entdel` of an entity that is already gone changes nothing, so it leaves the Redo alone.
#[test]
fn a_failed_direct_erase_after_a_routine_closed_the_editor_keeps_redo() {
    let mut s = Session::new();
    s.cmdline(r#"(progn (command "_.PLINE" '(0 0) '(6 0) '(6 6) '(0 6) "_Close") (setq victim (entlast)))"#).unwrap();
    let l = line(&mut s, [20.0, 20.0], [22.0, 20.0]);
    s.execute("block", &json!({ "name": "Door", "base": [20.0, 20.0], "handles": [l.hex()] })).unwrap();
    s.cmdline(r#"(command "_.ERASE" victim "")"#).unwrap();
    line(&mut s, [0.0, 90.0], [5.0, 90.0]);
    s.undo().unwrap();
    assert_eq!(s.state().unwrap().redo.len(), 1);
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    s.lisp_eval("(progn (command \"_.bclose\") (entdel victim))", false, false, Vec::new()).unwrap();

    assert!(!in_editor(&s));
    assert_eq!(s.state().unwrap().redo.len(), 1, "nothing was erased, so the undone line can still be redone");
}

/// A block definition that is refused (it would insert itself) changes nothing: Redo stays.
#[test]
fn a_refused_block_definition_after_a_routine_closed_the_editor_keeps_redo() {
    // `entmake` of an entity needs the entity-list codec, which the file I/O layer installs.
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let mut s = Session::new();
    let l = line(&mut s, [20.0, 20.0], [22.0, 20.0]);
    s.execute("block", &json!({ "name": "Door", "base": [20.0, 20.0], "handles": [l.hex()] })).unwrap();
    line(&mut s, [0.0, 90.0], [5.0, 90.0]);
    s.undo().unwrap();
    assert_eq!(s.state().unwrap().redo.len(), 1);
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    s.lisp_eval(
        r#"(progn (command "_.bclose")
        (entmake '((0 . "BLOCK") (2 . "Door") (70 . 0) (10 0.0 0.0 0.0)))
        (entmake '((0 . "INSERT") (2 . "Door") (10 0.0 0.0 0.0)))
        (entmake '((0 . "ENDBLK"))))"#,
        false,
        false,
        Vec::new(),
    )
    .unwrap();

    assert!(!in_editor(&s));
    assert_eq!(s.doc().unwrap().blocks["Door"].entities.len(), 1, "the definition that inserts itself was refused");
    assert_eq!(s.state().unwrap().redo.len(), 1, "nothing was defined, so the undone line can still be redone");
}

/// A host with a Redo and a routine that closed the editor under itself: `code` runs in it.
fn host_redo_then_routine_closes_editor(code: &str) -> (Session, usize) {
    let mut s = Session::new();
    let l = line(&mut s, [20.0, 20.0], [22.0, 20.0]);
    s.execute("block", &json!({ "name": "Door", "base": [20.0, 20.0], "handles": [l.hex()] })).unwrap();
    line(&mut s, [0.0, 90.0], [5.0, 90.0]);
    s.undo().unwrap();
    assert_eq!(s.state().unwrap().redo.len(), 1);
    // The host's history: inside the editor `undo` is the editor's own.
    let host_undo = undo_len(&s);
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.lisp_eval(&format!("(progn (command \"_.bclose\") {code})"), false, false, Vec::new()).unwrap();
    assert!(!in_editor(&s));
    (s, host_undo)
}

/// A refused `entmake` of a STYLE changes nothing: Redo stays.
#[test]
fn a_refused_style_after_a_routine_closed_the_editor_keeps_redo() {
    let (s, _) = host_redo_then_routine_closes_editor(
        r#"(entmake '((0 . "STYLE") (2 . "Standard") (70 . 0) (40 . 0.0) (41 . 1.0) (50 . 0.0) (71 . 0) (3 . "txt") (4 . "")))"#,
    );
    assert_eq!(s.doc().unwrap().text_styles.iter().filter(|t| t.name.eq_ignore_ascii_case("Standard")).count(), 1, "no second Standard");
    assert_eq!(s.state().unwrap().redo.len(), 1, "nothing was made, so the undone line can still be redone");
}

/// A STYLE that is made is a direct edit after the editor changed: it ends Redo.
#[test]
fn a_made_style_after_a_routine_closed_the_editor_clears_redo() {
    let (s, host_undo) = host_redo_then_routine_closes_editor(
        r#"(entmake '((0 . "STYLE") (2 . "Notes") (70 . 0) (40 . 0.0) (41 . 1.0) (50 . 0.0) (71 . 0) (3 . "txt") (4 . "")))"#,
    );
    assert!(s.doc().unwrap().text_styles.iter().any(|t| t.name == "Notes"), "the style was made");
    assert_eq!(s.state().unwrap().redo.len(), 0, "a direct edit of the host ends its Redo");
    assert_eq!(undo_len(&s), host_undo, "a direct edit after the editor changed is no undo step of its own");
}

/// A refused close must not run the outer command's association pass on the block the handler
/// switched to, against the drawing it was started in.
#[test]
fn a_refused_close_leaves_the_successor_editors_hatches_alone() {
    let mut s = host();
    // Leaf gets an associative hatch whose loop does not match its source: a pass that takes the
    // hatch for a new one detaches it.
    s.cmdline(
        r#"(progn (setvar "HPASSOC" 1)
        (command "_.PLINE" '(40 0) '(46 0) '(46 6) '(40 6) "_Close") (setq a (entlast))
        (command "_.PLINE" '(60 0) '(66 0) '(66 6) '(60 6) "_Close") (setq b (entlast))
        (command "_.HATCH" "_u" "45" 1 "_n" (ssadd a) ""))"#,
    )
    .unwrap();
    let hatch = s.doc().unwrap().model.iter().find_map(|e| matches!(e.kind, cadcraft_engine::doc::EntityKind::Hatch(_)).then_some(e.handle)).unwrap();
    let plines: Vec<Handle> = s.doc().unwrap().model.iter().filter(|e| e.handle != hatch).map(|e| e.handle).collect();
    let second = plines[0];
    s.doc_mut()
        .unwrap()
        .modify_entity(hatch, |e| {
            if let cadcraft_engine::doc::EntityKind::Hatch(h) = &mut e.kind {
                h.loops[0].sources = vec![second];
            }
        })
        .unwrap();
    let mut picks = plines.clone();
    picks.push(hatch);
    s.execute("block", &json!({ "name": "Mixed", "base": [40.0, 0.0], "handles": picks.iter().map(|h| h.hex()).collect::<Vec<_>>() })).unwrap();
    s.set_selection(Vec::new());
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();
    s.lisp_eval("(defun *error* (m) (command \"_.bedit\" \"Mixed\"))", false, false, Vec::new()).unwrap();
    s.lisp_eval("(getint \"n: \")", false, false, Vec::new()).unwrap();

    assert!(s.execute("bclose", &json!({ "save": false })).is_err());

    assert_eq!(s.state().unwrap().block_editor(), Some("Mixed"));
    let associative = s.doc().unwrap().model.iter().find_map(|e| match &e.kind {
        cadcraft_engine::doc::EntityKind::Hatch(h) => Some(h.associative),
        _ => None,
    });
    assert_eq!(associative, Some(true), "the refused close changed nothing in Mixed");
}

/// U inside a routine that closed the editor goes on to the host's own steps: it takes the last
/// one back, and what it put on Redo stays there when the routine ends.
#[test]
fn a_routine_u_after_closing_the_editor_keeps_the_redo_it_made() {
    let mut s = host();
    line(&mut s, [0.0, 90.0], [5.0, 90.0]);
    let host_undo = undo_len(&s);
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    s.lisp_eval("(progn (command \"_.bclose\") (command \"_.u\"))", false, false, Vec::new()).unwrap();

    assert!(!in_editor(&s));
    assert_eq!(undo_len(&s), host_undo - 1, "U took the host's last step back");
    assert_eq!(s.state().unwrap().redo.len(), 1, "and REDO can bring it back");
}

/// The routine opens and closes the editor again after its direct edit: Redo went at the edit,
/// not at the end, so the second switch cannot bring it back.
#[test]
fn a_direct_erase_then_another_editor_round_trip_keeps_redo_cleared() {
    let mut s = Session::new();
    s.cmdline(r#"(progn (command "_.PLINE" '(0 0) '(6 0) '(6 6) '(0 6) "_Close") (setq victim (entlast)))"#).unwrap();
    let l = line(&mut s, [20.0, 20.0], [22.0, 20.0]);
    s.execute("block", &json!({ "name": "Door", "base": [20.0, 20.0], "handles": [l.hex()] })).unwrap();
    line(&mut s, [0.0, 90.0], [5.0, 90.0]);
    s.undo().unwrap();
    assert_eq!(s.state().unwrap().redo.len(), 1);
    s.execute("bedit", &json!({ "name": "Door" })).unwrap();

    s.lisp_eval("(progn (command \"_.bclose\") (entdel victim) (command \"_.bedit\" \"Door\") (command \"_.bclose\"))", false, false, Vec::new())
        .unwrap();

    assert!(!in_editor(&s));
    assert_eq!(s.state().unwrap().redo.len(), 0);
}
