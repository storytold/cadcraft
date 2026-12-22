//! U, UNDO and REDO inside a LISP routine, as AutoCAD 2024 runs them (accoreconsole: a line A, a
//! line B, a circle C and a line D, then one routine, then the drawing's `entnext` order read back).

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::Handle;
use serde_json::json;

use crate::alias_lock::alias_lock;

/// A session with A, B, C and D in draw order, each its own undo step, and their handles.
fn drawing() -> (Session, Vec<Handle>) {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.execute("line", &json!({ "points": [[0, 10], [10, 10]] })).unwrap();
    s.execute("circle", &json!({ "center": [5, 25], "radius": 3 })).unwrap();
    s.execute("line", &json!({ "points": [[0, 40], [10, 40]] })).unwrap();
    let hs = handles(&s);
    (s, hs)
}

fn handles(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().model.iter().map(|e| e.handle).collect()
}

/// The drawing's objects in draw order: A to D by their handles, E for any other.
fn order(s: &Session, hs: &[Handle]) -> String {
    let name = |h: &Handle| hs.iter().position(|x| x == h).map_or('E', |i| (b'A' + i as u8) as char);
    handles(s).iter().map(|h| name(h).to_string()).collect::<Vec<_>>().join(" ")
}

/// Run `parts` as ONE routine, `@A`…`@D` standing for the objects.
fn routine(s: &mut Session, hs: &[Handle], parts: &[&str]) {
    let mut code = format!("(progn {})", parts.join(" "));
    for (i, h) in hs.iter().enumerate() {
        code = code.replace(&format!("@{}", (b'A' + i as u8) as char), &format!("(handent \"{}\")", h.hex()));
    }
    s.cmdline(&code).unwrap();
    assert!(s.running.is_none(), "{code}: {}", s.prompt_text());
}

const EB: &str = "(command \"_.ERASE\" @B \"\")";
const EC: &str = "(command \"_.ERASE\" @C \"\")";
const U: &str = "(command \"_.U\")";
const LINE: &str = "(command \"_.LINE\" '(0.0 50.0) '(10.0 50.0) \"\")";
const MAKE: &str = "(entmake '((0 . \"LINE\") (8 . \"0\") (10 0.0 60.0 0.0) (11 10.0 60.0 0.0)))";

#[test]
fn a_drawing_command_while_a_routine_yields_is_busy_then_its_own_step() {
    // The routine draws, gives the interface a frame, then draws again. An independent command
    // must neither join the routine's step nor answer its next input: it is refused while the
    // routine is active. Once the frames end the routine, the command runs as its own step.
    let routine = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
            (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (command "_.LINE" '(0 20) '(10 20) "") (princ))"#;
    let lines = |s: &Session| s.doc().unwrap().model.handles().len();
    // The typed command line and the programmatic route (engine.execute, control, MCP) both
    // refuse without changing the drawing.
    for typed in [false, true] {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.cmdline(routine).unwrap();
        assert!(s.lisp_busy(), "the routine gave the interface a frame");
        let before = lines(&s);
        let refused = if typed {
            s.cmdline("LINE 0,30 10,30 ").unwrap_err()
        } else {
            s.execute("line", &json!({ "points": [[0, 30], [10, 30]] })).unwrap_err()
        };
        assert!(refused.to_string().contains("busy"), "{refused}");
        assert_eq!(lines(&s), before, "the refused command changed nothing (typed: {typed})");
        assert!(s.lisp_busy(), "the refused command left the routine where it was (typed: {typed})");
        assert!(s.execute("drawing.inspect", &json!({})).is_ok(), "inspection still works while the routine is active");
        for _ in 0..100 {
            if !s.lisp_busy() {
                break;
            }
            s.lisp_tick();
        }
        assert!(
            !s.lisp_running(),
            "the routine finished in its frames (typed: {typed}): busy={} running={} prompt={:?} log={:?}",
            s.lisp_busy(),
            s.running.is_some(),
            s.prompt_text(),
            s.log
        );
        assert_eq!(lines(&s), 3, "the routine's two lines are there (typed: {typed})");
        if typed {
            s.cmdline("LINE 0,30 10,30 ").unwrap();
        } else {
            s.execute("line", &json!({ "points": [[0, 30], [10, 30]] })).unwrap();
        }
        assert_eq!(lines(&s), 4, "the command runs after the routine (typed: {typed})");
        s.cmdline("U").unwrap();
        assert_eq!(lines(&s), 3, "U takes back the command's line, not the routine's (typed: {typed})");
        s.cmdline("U").unwrap();
        assert_eq!(lines(&s), 1, "the routine's two lines are one step (typed: {typed})");
    }
}

#[test]
fn a_typed_command_does_not_answer_a_routines_point_prompt() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let routine = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
            (setq p (getpoint "Point: "))
            (command "_.LINE" '(0 20) '(10 20) "") (princ))"#;
    s.cmdline(routine).unwrap();
    assert!(s.lisp_running());
    assert!(!s.lisp_busy(), "the routine waits for its own point");
    let lines = |s: &Session| s.doc().unwrap().model.handles().len();
    let before = lines(&s);
    let refused = s.cmdline("LINE 0,30 10,30 ").unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!(lines(&s), before, "the command's coordinates did not reach the drawing");
    assert!(s.lisp_running(), "the routine still waits for its point");
    assert!(s.prompt_text().contains("Point"), "the prompt is still the routine's: {}", s.prompt_text());
    // The routine's own answer carries it on and ends it.
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(5.0, 5.0))).unwrap();
    assert!(!s.lisp_running(), "the routine took the point and finished");
    assert_eq!(lines(&s), 3, "the routine drew its two lines");
    s.execute("line", &json!({ "points": [[0, 30], [10, 30]] })).unwrap();
    assert_eq!(lines(&s), 4);
    s.cmdline("U").unwrap();
    assert_eq!(lines(&s), 3, "U takes the external command's line");
    s.cmdline("U").unwrap();
    assert_eq!(lines(&s), 1, "the routine's two lines are one step");
}

#[test]
fn a_routine_that_opens_the_block_editor_leaves_layout_new_refused() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = handles(&s)[0];
    s.execute("block", &json!({ "name": "K", "base": [0, 0], "handles": [h.hex()], "keep": "delete" })).unwrap();
    let layouts = s.doc().unwrap().layouts.len();
    let routine = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
            (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (command "_.BEDIT" "K") (princ))"#;
    s.cmdline(routine).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    // A layout command asked for before the routine reaches BEDIT is refused there, not started
    // and later allowed through the guard it passed before the routine ran on.
    let refused = s.start("layout.new").unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    for _ in 0..100 {
        if !s.lisp_busy() {
            break;
        }
        s.lisp_tick();
    }
    assert!(!s.lisp_running(), "the routine finished: {:?}", s.log);
    assert!(s.state().unwrap().block_edit.is_some(), "the routine opened the Block Editor: {:?}", s.log);
    let refused = s.start("layout.new").unwrap_err();
    assert!(refused.to_string().contains("Block Editor"), "{refused}");
    let refused = s.execute("layout.new", &json!({ "name": "During" })).unwrap_err();
    assert!(refused.to_string().contains("Block Editor"), "{refused}");
    assert_eq!(s.doc().unwrap().layouts.len(), layouts, "no layout was created in the editor");
}

#[test]
fn a_person_command_after_a_routine_yields_keeps_person_origin() {
    let mut s = Session::new();
    let routine = r#"(progn (setq i 0) (while (< i 600000) (setq i (1+ i)))
            (command "_.LINE" '(0 10) '(10 10) "") (princ))"#;
    s.cmdline(routine).unwrap();
    assert!(s.lisp_busy());
    let started = s.commands_started;
    let origin = s.command_origin();
    let refused = s.start("insert").unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!(s.commands_started, started, "a refused start does not count as a command");
    assert_eq!(s.command_origin(), origin, "a refused start does not record its origin");
    assert!(s.lisp_busy(), "the routine still owns the drawing");
    for _ in 0..100 {
        if !s.lisp_busy() {
            break;
        }
        s.lisp_tick();
    }
    assert!(!s.lisp_running(), "busy={} running={} prompt={:?} log={:?}", s.lisp_busy(), s.running.is_some(), s.prompt_text(), s.log);
    // Nothing of the routine's start can overwrite the origin now that a person starts it.
    s.start("insert").unwrap();
    assert_eq!(s.command_origin(), cadcraft_engine::Origin::Person);
    s.cancel();
}

#[test]
fn u_in_a_routine_takes_back_the_routines_last_command() {
    // (case, the routine, the drawing's order afterwards)
    let cases: [(&str, &[&str], &str); 9] = [
        ("U-001: ERASE, U", &[EB, U], "A B C D"),
        ("U-002: two erases, U", &[EB, EC, U], "A C D"),
        ("U-003: two erases, U, U", &[EB, EC, U, U], "A B C D"),
        ("U-005: entdel, ERASE, U", &["(entdel @B)", EC, U], "A C D"),
        ("U-006: ERASE, entdel, U", &[EB, "(entdel @C)", U], "A B C D"),
        ("U-007: LINE, U, REDO", &[LINE, U, "(command \"_.REDO\")"], "A B C D E"),
        ("U-008: two erases, UNDO 2", &[EB, EC, "(command \"_.UNDO\" \"2\")"], "A B C D"),
        ("U-012: ERASE, entmake, U", &[EB, MAKE, U], "A B C D"),
        // OOPS-011 had an OOPS after the U, which brought B back: B was still erased.
        ("OOPS-011: ERASE, LINE, U", &[EB, LINE, U], "A C D"),
    ];
    for (case, parts, want) in cases {
        let (mut s, hs) = drawing();
        routine(&mut s, &hs, parts);
        assert_eq!(order(&s, &hs), want, "{case}");
    }
}

#[test]
fn the_routine_is_still_one_undo_step_after_it() {
    let (mut s, hs) = drawing();
    let depth = s.state().unwrap().undo.len();
    routine(&mut s, &hs, &[EB, EC, LINE, U, "(entdel @A)"]);
    assert_eq!(order(&s, &hs), "D");
    assert_eq!(s.state().unwrap().undo.len(), depth + 1);
    s.cmdline("U").unwrap();
    assert_eq!(order(&s, &hs), "A B C D");
    s.cmdline("REDO").unwrap();
    assert_eq!(order(&s, &hs), "D");
}

#[test]
fn u_with_nothing_of_the_routine_left_takes_back_the_step_before_it() {
    let (mut s, hs) = drawing();
    let depth = s.state().unwrap().undo.len();
    routine(&mut s, &hs, &[EB, U, U]);
    // The second U takes back D's line, drawn before the routine.
    assert_eq!(order(&s, &hs), "A B C");
    assert_eq!(s.state().unwrap().undo.len(), depth - 1, "the routine changed nothing more of its own");
    // A command after that makes the routine's step, from where the U took the drawing.
    routine(&mut s, &hs, &[EB, U, U, "(command \"_.ERASE\" @A \"\")"]);
    assert_eq!(order(&s, &hs), "B");
    s.cmdline("U").unwrap();
    assert_eq!(order(&s, &hs), "A B");
}

#[test]
fn undo_off_still_refuses_inside_a_routine() {
    let (mut s, hs) = drawing();
    routine(&mut s, &hs, &["(command \"_.UNDO\" \"_C\" \"_N\")", EB, U]);
    assert_eq!(order(&s, &hs), "A C D");
}

#[test]
fn redo_inside_a_routine_brings_back_the_last_u_first() {
    // U past the routine's own command, then REDO: the drawing's step comes back, not the erase.
    let (mut s, hs) = drawing();
    let depth = s.state().unwrap().undo.len();
    routine(&mut s, &hs, &[EB, U, U, "(command \"_.REDO\")"]);
    assert_eq!(order(&s, &hs), "A B C D");
    assert_eq!(s.state().unwrap().undo.len(), depth, "the routine left nothing of its own to undo");
    // A command inside the routine ends what REDO could bring back from before it.
    let (mut s, hs) = drawing();
    s.cmdline("U").unwrap();
    assert_eq!(order(&s, &hs), "A B C");
    routine(&mut s, &hs, &[EB, "(command \"_.REDO\")"]);
    assert_eq!(order(&s, &hs), "A C");
}

#[test]
fn a_command_without_prompts_is_a_step_of_the_routine_too() {
    // HATCHTOBACK runs as its JSON form from a routine; U takes it back, not the hatch.
    let mut s = Session::new();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    let rect = handles(&s)[0];
    s.execute("hatch", &json!({ "handles": [rect.hex()], "pattern": "SOLID" })).unwrap();
    let both = handles(&s);
    assert_eq!(both.len(), 2);
    s.cmdline("(progn (command \"_.HATCHTOBACK\") (command \"_.U\"))").unwrap();
    assert_eq!(handles(&s), both);
}

#[test]
fn undo_control_one_keeps_only_the_routines_last_command() {
    // As UNDO Control One keeps only the drawing's last step: the second U goes on to the step
    // before the routine (D's line), the drawing as it was then.
    let (mut s, hs) = drawing();
    routine(&mut s, &hs, &["(command \"_.UNDO\" \"_C\" \"_O\")", EB, EC, U, U]);
    assert_eq!(order(&s, &hs), "A B C");
}

#[test]
fn restoring_the_current_layer_keeps_the_previous_undo_step() {
    for cancelled in [false, true] {
        let mut s = Session::new();
        s.execute("layer.new", &json!({ "name": "Other" })).unwrap();
        s.execute("setvar", &json!({ "name": "CLAYER", "value": "0" })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        let before = s.doc().unwrap().clone();

        if cancelled {
            s.cmdline(r#"(defun *error* (msg) (setvar "CLAYER" "0") (princ))"#).unwrap();
            s.cmdline(r#"(progn (setvar "CLAYER" "Other") (getpoint))"#).unwrap();
            assert_ne!(s.doc().unwrap().header.get("CLAYER"), before.header.get("CLAYER"));
            s.cancel();
        } else {
            s.cmdline(r#"(progn (setvar "CLAYER" "Other") (setvar "CLAYER" "0"))"#).unwrap();
        }

        assert_eq!(s.doc().unwrap(), &before);
        s.execute("u", &json!({})).unwrap();
        assert!(s.doc().unwrap().model.is_empty(), "The restored layer took an Undo step. Cancelled: {cancelled}");
    }
}

#[test]
fn saving_in_a_routine_after_restoring_the_layer_keeps_the_drawing_clean() {
    use cadcraft_engine::cmd::file::{IoHooks, set_io};

    set_io(IoHooks {
        read: |b, n| cadcraft_io::read(b, n).map_err(|e| e.to_string()),
        write: |d, n| cadcraft_io::write(d, n).map_err(|e| e.to_string()),
        plot: None,
    });
    let temp = crate::temp_dir::TempDir::new("lisp-save");
    let path = temp.path_str("drawing.dxf");
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "Other" })).unwrap();
    s.execute("setvar", &json!({ "name": "CLAYER", "value": "0" })).unwrap();
    s.execute("saveas", &json!({ "path": path })).unwrap();
    let saved_before = std::fs::read(&path).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    assert!(s.state().unwrap().is_dirty());

    s.cmdline(r#"(progn (setvar "CLAYER" "Other") (setvar "CLAYER" "0") (command "_.QSAVE") (princ))"#).unwrap();

    assert_ne!(std::fs::read(&path).unwrap(), saved_before, "QSAVE wrote the line");
    assert!(!s.state().unwrap().is_dirty(), "the routine left the drawing as saved");
    s.execute("u", &json!({})).unwrap();
    assert!(s.doc().unwrap().model.is_empty(), "Undo takes back the line");
    assert!(s.state().unwrap().is_dirty(), "the saved file still contains the line");
}

#[test]
fn restoring_the_layer_after_drawing_keeps_the_routines_undo_step() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "Other" })).unwrap();
    s.execute("setvar", &json!({ "name": "CLAYER", "value": "0" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let before = handles(&s);

    routine(&mut s, &before, &[r#"(setvar "CLAYER" "Other")"#, LINE, r#"(setvar "CLAYER" "0")"#]);
    assert_eq!(handles(&s).len(), before.len() + 1);
    s.execute("u", &json!({})).unwrap();
    assert_eq!(handles(&s), before);
}

#[test]
fn a_routine_keeps_as_many_steps_as_the_drawing() {
    use cadcraft_engine::undoctl::MAX_UNDO;
    let (mut s, hs) = drawing();
    // Two lines more than the routine keeps steps for, then a U for each kept step and one more,
    // which goes on to the drawing's step before the routine (D's line): the drawing as it was
    // then, without the two lines whose steps went.
    let code =
        format!("(progn (repeat {} (command \"_.LINE\" '(0.0 50.0) '(10.0 50.0) \"\")) (repeat {} (command \"_.U\")))", MAX_UNDO + 2, MAX_UNDO + 1);
    s.cmdline(&code).unwrap();
    assert!(s.running.is_none());
    assert_eq!(order(&s, &hs), "A B C");
}

/// A person replacing the command a routine paused in is the replacement exception. Cancelling
/// that command can run the routine's `*error*` handler; when the handler only yields, the routine
/// still owns the drawing, so the person's command must not start or record its own undo step yet.
#[test]
fn a_replacement_command_does_not_start_while_the_error_handler_yields() {
    let mut s = Session::new();
    s.cmdline(r#"(defun *error* (msg) (setq i 0) (while (< i 600000) (setq i (1+ i))))"#).unwrap();
    s.cmdline(r#"(command "_.LINE" "0,0" pause)"#).unwrap();
    assert!(s.running.is_some(), "the routine's LINE waits for the person: {:?}", s.prompt_text());
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine waits in a paused command");
    let started = s.commands_started;
    let origin = s.command_origin();
    let refused = s.start("line").unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!(s.commands_started, started, "a refused start does not count as a command");
    assert_eq!(s.command_origin(), origin, "a refused start does not record its origin");
    assert!(s.lisp_busy(), "the error handler gave the interface a frame");
    assert!(s.running.is_none(), "the paused command was cancelled, as the replacement does");
    assert_eq!(s.doc().unwrap().model.handles().len(), 0, "nothing was drawn");
    for _ in 0..100 {
        if !s.lisp_busy() {
            break;
        }
        s.lisp_tick();
    }
    assert!(
        !s.lisp_running(),
        "the handler finished: busy={} running={} prompt={:?} log={:?}",
        s.lisp_busy(),
        s.running.is_some(),
        s.prompt_text(),
        s.log
    );
    s.start("line").unwrap();
    assert_eq!(s.command_origin(), cadcraft_engine::Origin::Person);
    s.cancel();
}

/// The same replacement, but the handler asks for a point: the routine now waits for its own
/// input, which must not receive the person's replacement command or its tokens.
#[test]
fn a_replacement_command_does_not_start_while_the_error_handler_waits_for_input() {
    let mut s = Session::new();
    s.cmdline(r#"(defun *error* (msg) (getpoint "Handler point: "))"#).unwrap();
    s.cmdline(r#"(command "_.LINE" "0,0" pause)"#).unwrap();
    assert!(s.running.is_some(), "the routine's LINE waits for the person: {:?}", s.prompt_text());
    let started = s.commands_started;
    let origin = s.command_origin();
    let refused = s.start("line").unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!(s.commands_started, started, "a refused start does not count as a command");
    assert_eq!(s.command_origin(), origin, "a refused start does not record its origin");
    assert!(s.lisp_running(), "the handler still owns the drawing");
    assert!(s.prompt_text().contains("Handler point"), "the handler's prompt is untouched: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.handles().len(), 0, "nothing was drawn");
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(1.0, 1.0))).unwrap();
    assert!(!s.lisp_running(), "the handler took the point and finished: {:?}", s.log);
    s.start("line").unwrap();
    assert_eq!(s.command_origin(), cadcraft_engine::Origin::Person);
    s.cancel();
}

/// A getpoint prompt with INITGET keywords shows `accept.text` in its prompt, but it accepts only
/// a keyword or a point, not arbitrary text. A command line naming a drawing command must not be
/// read as its answer, so none of the coordinates after it can reach the routine.
#[test]
fn a_typed_command_is_busy_at_a_keyword_point_prompt_that_takes_no_text() {
    let mut s = Session::new();
    s.cmdline(r#"(progn (initget "Close") (setq p (getpoint "Point: ")) (command "_.LINE" pause pause) (princ))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine waits at its getpoint: {:?}", s.prompt_text());
    let started = s.commands_started;
    let refused = s.cmdline("LINE 0,30 10,30 ").unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!(s.commands_started, started, "no command started");
    assert!(s.lisp_running(), "the routine still waits for its own point");
    assert!(s.prompt_text().contains("Point"), "the prompt did not take the command line: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.handles().len(), 0, "no coordinate answered or drew anything");
    // A real keyword still answers the routine.
    s.cmdline("Close").unwrap();
    assert_eq!(s.prompt_text(), "LINE Specify first point:", "the routine ran on to its LINE: {:?}", s.log);
    s.cancel();
    s.cancel();
}

/// An alias is looked up only after the prompt's own input kinds: an integer that is also an
/// alias is the integer the routine asked for, not a command.
#[test]
fn a_number_that_is_a_command_alias_answers_the_routines_integer_prompt() {
    /// The alias store is process-wide; clear it even when an assertion fails.
    struct ClearAliases;
    impl Drop for ClearAliases {
        fn drop(&mut self) {
            let mut s = Session::new();
            let _ = s.execute("aliasedit", &json!({ "clear": true }));
        }
    }
    let _one = alias_lock();
    let _clear = ClearAliases;
    let mut s = Session::new();
    s.execute("aliasedit", &json!({ "set": { "4242": "line" } })).unwrap();
    assert_eq!(cadcraft_engine::cmd::resolve_alias("4242"), "line");
    s.cmdline(r#"(getint "N: ")"#).unwrap();
    assert!(s.lisp_running(), "the routine waits for its integer");
    s.cmdline("4242").unwrap();
    assert!(!s.lisp_running(), "the integer answered the prompt: {:?}", s.log);
    assert!(s.log.iter().any(|l| l.contains("4242")), "the routine saw the number: {:?}", s.log);
    // Outside a prompt the alias still starts its command.
    s.cmdline("4242 0,0 10,0 ").unwrap();
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "the alias started LINE when no prompt waited");
    s.execute("aliasedit", &json!({ "clear": true })).unwrap();
}

/// A command name is still free text where the prompt really takes text: a `getstring`, and any
/// `get…` with INITGET bit 128. The command-line guard must not refuse those answers.
#[test]
fn a_command_name_is_still_free_text_where_the_prompt_takes_it() {
    let mut s = Session::new();
    s.cmdline(r#"(getstring "Text: ")"#).unwrap();
    s.cmdline("LINE").unwrap();
    assert!(!s.lisp_running(), "GETSTRING took LINE as its text: {:?}", s.log);

    s.cmdline(r#"(progn (initget 128) (setq n (getint "N: ")) (princ))"#).unwrap();
    assert!(s.lisp_running(), "the integer prompt waits");
    s.cmdline("LINE").unwrap();
    assert!(!s.lisp_running(), "INITGET 128 lets the integer prompt take LINE as text: {:?}", s.log);
}

// ---------- the routine owns the drawing's viewport view and its undo ----------

/// A drawing in the Model tab whose `Layout1` has one floating viewport: (session, viewport).
fn layout_session() -> (Session, Handle) {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let r = s.execute("mview", &json!({ "p1": [20, 20], "p2": [220, 120] })).unwrap();
    let h = Handle::parse_hex(r["viewports"][0].as_str().unwrap()).unwrap();
    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    (s, h)
}

/// The twist the viewport keeps in the drawing, in degrees.
fn viewport_twist(s: &Session, h: Handle) -> f64 {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        cadcraft_doc::EntityKind::Viewport(vp) => Some(vp.twist.to_degrees()),
        _ => None,
    }
    .expect("the layout's viewport")
}

/// A routine that draws, gives the interface a frame, then draws again.
const YIELDING: &str = r#"(progn (command "_.LINE" '(0 10) '(10 10) "")
    (setq i 0) (while (< i 600000) (setq i (1+ i)))
    (command "_.LINE" '(0 20) '(10 20) "") (princ))"#;

/// Run the frames until the routine that owns the drawing ends.
fn finish(s: &mut Session) {
    for _ in 0..100 {
        if !s.lisp_running() {
            break;
        }
        s.lisp_tick();
    }
    assert!(!s.lisp_running(), "the routine finished: busy={} prompt={:?} log={:?}", s.lisp_busy(), s.prompt_text(), s.log);
}

/// A viewport's stored view is the drawing's, so an outside VIEW SET or DVIEW TWist must not change
/// it while a routine owns the drawing: the edit would join the routine's single step. Both are
/// refused while the routine yields, the viewport and the routine's steps are kept, and once the
/// routine ends the same requests are steps of their own.
#[test]
fn a_viewport_twist_cannot_join_a_routine_that_owns_the_drawing() {
    let (mut s, h) = layout_session();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("mspace", &json!({ "handle": h.hex() })).unwrap();
    let twist = viewport_twist(&s, h);
    let undo = s.state().unwrap().undo.len();
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    let before = s.state().unwrap().doc.clone();
    let requests = [("dview", json!({ "twist": 30 })), ("view.set", json!({ "center": [0, 0], "height": 5, "twist": 30 }))];
    for (id, params) in &requests {
        let id = *id;
        let refused = s.execute(id, params).unwrap_err();
        assert!(refused.to_string().contains("busy"), "{id}: {refused}");
        let refused = s.start(id).unwrap_err();
        assert!(refused.to_string().contains("busy"), "{id} typed: {refused}");
        assert!((viewport_twist(&s, h) - twist).abs() < 1e-9, "{id}: the viewport kept its twist");
        assert!(std::sync::Arc::ptr_eq(&before, &s.state().unwrap().doc), "{id}: the drawing was not written");
        assert_eq!(s.state().unwrap().undo.len(), undo, "{id}: no step was recorded");
        assert!(s.lisp_busy(), "{id}: the routine still owns the drawing");
    }
    assert!(s.execute("drawing.inspect", &json!({})).is_ok(), "inspection still runs");
    finish(&mut s);
    assert_eq!(s.doc().unwrap().model.handles().len(), 3, "the seed and the routine's two lines");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "the routine is one step");
    // Once the routine has ended, the request runs and is a step of its own.
    for (id, params) in requests {
        s.execute(id, &params).unwrap();
        assert!((viewport_twist(&s, h) - 30.0).abs() < 1e-9, "{id}: the viewport took the twist");
        assert_eq!(s.state().unwrap().undo.len(), undo + 2, "{id}: one step of its own");
        s.execute("u", &json!({})).unwrap();
        assert!((viewport_twist(&s, h) - twist).abs() < 1e-9, "{id}: U takes its step back");
        s.execute("redo", &json!({})).unwrap();
        assert!((viewport_twist(&s, h) - 30.0).abs() < 1e-9, "{id}: REDO brings it back");
        s.execute("u", &json!({})).unwrap();
        assert_eq!(s.state().unwrap().undo.len(), undo + 1);
    }
    s.execute("u", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "the next U takes the routine's step");
}

/// U, UNDO, REDO and MREDO change the drawing and the steps above it with no step of their own: an
/// outside one would take back what the routine holds. They are refused while it yields, and once
/// it has ended U takes back its step.
#[test]
fn undo_cannot_take_back_what_a_routine_holds() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let undo = s.state().unwrap().undo.len();
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    for id in ["u", "undo", "redo", "mredo"] {
        let refused = s.execute(id, &json!({})).unwrap_err();
        assert!(refused.to_string().contains("busy"), "{id}: {refused}");
        assert_eq!(s.doc().unwrap().model.handles().len(), 2, "{id}: nothing was taken back");
        assert_eq!(s.state().unwrap().undo.len(), undo, "{id}: no step was taken or added");
        assert!(s.lisp_busy(), "{id}: the routine still owns the drawing");
    }
    for typed in ["U", "UNDO", "REDO", "MREDO"] {
        let refused = s.cmdline(typed).unwrap_err();
        assert!(refused.to_string().contains("busy"), "{typed}: {refused}");
    }
    assert!(s.start("undo").is_err(), "the interactive route is refused too");
    assert_eq!(s.doc().unwrap().model.handles().len(), 2, "no refused route changed the drawing");
    assert_eq!(s.state().unwrap().undo.len(), undo);
    finish(&mut s);
    assert_eq!(s.doc().unwrap().model.handles().len(), 3, "the routine's two lines");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "the routine is one step");
    s.cmdline("U").unwrap();
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "U takes the routine's step");
    assert_eq!(s.state().unwrap().undo.len(), undo);
}

/// The same refusals while the routine waits for its own point: its prompt takes no command, and
/// the drawing, the viewport and its steps are kept.
#[test]
fn undo_and_a_viewport_write_are_busy_while_a_routine_waits_for_its_point() {
    let (mut s, h) = layout_session();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("mspace", &json!({ "handle": h.hex() })).unwrap();
    let twist = viewport_twist(&s, h);
    s.cmdline(r#"(progn (command "_.LINE" '(0 10) '(10 10) "") (setq p (getpoint "Point: ")) (princ))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine waits for its own point: {:?}", s.prompt_text());
    let prompt = s.prompt_text();
    let undo = s.state().unwrap().undo.len();
    let requests = [("u", json!({})), ("redo", json!({})), ("view.set", json!({ "center": [0, 0], "height": 5, "twist": 30 }))];
    for (id, params) in requests {
        let refused = s.execute(id, &params).unwrap_err();
        assert!(refused.to_string().contains("busy"), "{id}: {refused}");
        assert_eq!(s.prompt_text(), prompt, "{id}: the routine's prompt is untouched");
        assert!((viewport_twist(&s, h) - twist).abs() < 1e-9, "{id}: the viewport kept its twist");
        assert_eq!(s.doc().unwrap().model.handles().len(), 2, "{id}: nothing was drawn or taken back");
        assert_eq!(s.state().unwrap().undo.len(), undo, "{id}: no step was taken or added");
        assert!(s.lisp_running(), "{id}: the routine still waits");
    }
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(5.0, 5.0))).unwrap();
    assert!(!s.lisp_running(), "the point answered the routine: {:?}", s.log);
    s.execute("view.set", &json!({ "center": [0, 0], "height": 5, "twist": 30 })).unwrap();
    assert!((viewport_twist(&s, h) - 30.0).abs() < 1e-9, "the request runs after the routine");
    s.cmdline("U").unwrap();
    assert!((viewport_twist(&s, h) - twist).abs() < 1e-9, "U takes back the viewport's step");
}

/// A view command that writes no drawing state still runs: on the Model tab the view is the
/// session's, while inside an unlocked viewport the same zoom would write the viewport entity.
#[test]
fn a_zoom_that_writes_no_drawing_still_runs_while_a_routine_yields() {
    let (mut s, h) = layout_session();
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    let view = s.state().unwrap().view();
    s.execute("zoom", &json!({ "mode": "in" })).unwrap();
    assert!(s.state().unwrap().view().height < view.height, "the session's view zoomed in");
    assert_eq!(s.doc().unwrap().model.handles().len(), 2, "the drawing was not written");
    // Inside the unlocked viewport the same zoom keeps its view in the drawing: busy.
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("mspace", &json!({ "handle": h.hex() })).unwrap();
    let before = s.state().unwrap().doc.clone();
    let refused = s.execute("zoom", &json!({ "mode": "in" })).unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert!(std::sync::Arc::ptr_eq(&before, &s.state().unwrap().doc), "the viewport was not written");
    finish(&mut s);
    assert_eq!(s.doc().unwrap().model.handles().len(), 3);
}

// ---------- ZOOM Previous and the Model tab's untiled twist ----------

/// The twist the Model tab keeps in the drawing: its untiled `*Active` VPORT record, or 0.
fn untiled_twist(s: &Session) -> f64 {
    s.doc().unwrap().vports.iter().find(|c| c.is_active()).and_then(|c| c.tiles.first()).map_or(0.0, |t| t.twist)
}

/// A Model-tab session whose view is twisted 30° and keeps that twist in the drawing, with the
/// untwisted view it replaced in the history: ZOOM Previous would put that twist back into it.
fn twisted_model_session() -> Session {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.execute("view.set", &json!({ "center": [0, 0], "height": 10, "twist": 30 })).unwrap();
    assert!((untiled_twist(&s) - 30.0f64.to_radians()).abs() < 1e-9, "the Model tab keeps its twist in the drawing");
    s
}

/// ZOOM Previous puts back a view that was current before, and the Model tab keeps a view's twist in
/// the drawing: an outside Previous must not pop the history and write that twist under a routine
/// that owns the drawing. Both documented spellings are refused while it yields, as is a typed
/// `Previous` (ZOOM's start cannot know the mode it will take), so the drawing, the history and the
/// routine's step stay as they were; once the routine ends, the same request puts the view back.
#[test]
fn zoom_previous_cannot_write_the_model_tabs_untiled_twist_while_a_routine_owns_the_drawing() {
    let mut s = twisted_model_session();
    let history = s.state().unwrap().view_history.len();
    assert!(history >= 1, "VIEW SET records the view it replaced");
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    let doc = s.state().unwrap().doc.clone();
    let undo = s.state().unwrap().undo.len();
    for mode in ["previous", "p"] {
        let refused = s.execute("zoom", &json!({ "mode": mode })).unwrap_err();
        assert!(refused.to_string().contains("busy"), "zoom {mode}: {refused}");
    }
    assert!(matches!(s.start("zoom.previous"), Err(cadcraft_engine::EngineError::Busy(_))));
    s.start("zoom").unwrap();
    s.input(cadcraft_engine::Input::Keyword("Previous".into())).unwrap();
    assert!(s.running.is_some(), "ZOOM kept prompting after the refusal: {:?}", s.log);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.state().unwrap().doc), "no previous view wrote the untiled twist");
    assert!((untiled_twist(&s) - 30.0f64.to_radians()).abs() < 1e-9, "the Model tab kept its twist");
    assert_eq!(s.state().unwrap().view_history.len(), history, "the history was not popped");
    assert_eq!(s.state().unwrap().undo.len(), undo, "no step was recorded");
    assert!(s.lisp_busy(), "the routine still owns the drawing");
    // End the outside ZOOM prompt before the routine submits the rest of its own command input.
    s.input(cadcraft_engine::Input::Cancel).unwrap();
    assert!(s.running.is_none() && s.lisp_busy(), "only the ZOOM prompt closed");
    assert_eq!(s.state().unwrap().view_history.len(), history, "closing ZOOM kept the previous view");
    finish(&mut s);
    let after_routine = s.state().unwrap().undo.len();
    assert!(after_routine > undo, "the routine's drawing is one step of its own");
    // Once the routine has ended, Previous puts the untwisted view back: the record goes with it,
    // and ZOOM records no undo step of its own.
    s.execute("zoom", &json!({ "mode": "previous" })).unwrap();
    assert!(untiled_twist(&s).abs() < 1e-9, "the previous view's twist is the drawing's now");
    assert_eq!(s.state().unwrap().view_history.len(), history - 1, "Previous popped the recorded view");
    assert_eq!(s.state().unwrap().undo.len(), after_routine, "ZOOM still records no undo step");
}

/// While the routine waits for its own point, the outside Previous changes nothing and leaves its
/// prompt alone; the point answers the routine, and the request then puts the view back.
#[test]
fn zoom_previous_keeps_a_routines_point_prompt_and_puts_the_view_back_after_the_answer() {
    let mut s = twisted_model_session();
    let history = s.state().unwrap().view_history.len();
    s.cmdline(r#"(progn (setq p (getpoint "Point: ")) (command "_.LINE" '(0 10) '(10 10) "") (princ))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine waits for its own point: {:?}", s.prompt_text());
    let prompt = s.prompt_text();
    let height = s.state().unwrap().view().height;
    let doc = s.state().unwrap().doc.clone();
    let undo = s.state().unwrap().undo.len();
    let refused = s.execute("zoom", &json!({ "mode": "previous" })).unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!(s.prompt_text(), prompt, "the routine's prompt is untouched");
    assert!(std::sync::Arc::ptr_eq(&doc, &s.state().unwrap().doc), "the untiled twist was not written");
    assert!((untiled_twist(&s) - 30.0f64.to_radians()).abs() < 1e-9, "the Model tab kept its twist");
    assert_eq!(s.state().unwrap().view_history.len(), history, "the history was not popped");
    assert!((s.state().unwrap().view().height - height).abs() < 1e-9, "the view did not move");
    assert_eq!(s.state().unwrap().undo.len(), undo, "no step was recorded");
    assert!(s.lisp_running(), "the routine still waits");
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(5.0, 5.0))).unwrap();
    assert!(!s.lisp_running(), "the point answered the routine: {:?}", s.log);
    s.execute("zoom", &json!({ "mode": "previous" })).unwrap();
    assert!(untiled_twist(&s).abs() < 1e-9, "the request runs after the routine");
}

/// Previous is judged by what it would write. ZOOM's other modes keep the twist the record has, so
/// they still run on the Model tab; Previous in paper space keeps the view in the session, and in a
/// locked viewport it pans the sheet, so both still run under a routine and write no drawing state.
#[test]
fn ordinary_navigation_still_runs_while_a_routine_owns_the_drawing() {
    fn menu_previous(s: &mut Session) {
        let height = s.state().unwrap().view().height;
        s.execute("zoom.in", &json!({})).unwrap();
        assert!(s.state().unwrap().view().height < height);
        s.start("zoom.previous").unwrap();
        assert!((s.state().unwrap().view().height - height).abs() < 1e-9, "the menu put back the previous view");
    }

    // The Model tab: ZOOM In and PAN keep the twist the record has.
    let mut s = twisted_model_session();
    let view = s.state().unwrap().view();
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    // The routine's first line is drawn: compare against the drawing as the frame left it.
    let doc = s.state().unwrap().doc.clone();
    s.execute("zoom", &json!({ "mode": "in" })).unwrap();
    assert!(s.state().unwrap().view().height < view.height, "the session's view zoomed in");
    s.execute("pan", &json!({ "center": [1.0, 1.0] })).unwrap();
    menu_previous(&mut s);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.state().unwrap().doc), "model navigation wrote no twist record");
    finish(&mut s);

    // Paper space: the sheet's view is the session's, and the viewport keeps its own.
    let (mut s, h) = layout_session();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("zoom", &json!({ "mode": "in" })).unwrap();
    let paper = s.state().unwrap().view().height;
    let vp = viewport_view(&s, h);
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    let doc = s.state().unwrap().doc.clone();
    s.execute("zoom", &json!({ "mode": "previous" })).unwrap();
    assert!((s.state().unwrap().view().height - paper).abs() > 1e-9, "paper space took its previous view");
    menu_previous(&mut s);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.state().unwrap().doc), "the drawing was not written");
    assert_eq!(viewport_view(&s, h), vp, "the viewport kept its own stored view");
    finish(&mut s);

    // A locked viewport pans its sheet instead of its view: Previous is still the session's.
    s.execute("mspace", &json!({ "handle": h.hex() })).unwrap();
    s.execute("mview", &json!({ "option": "lock", "handles": [h.hex()], "locked": true })).unwrap();
    assert!(!s.view_writes_drawing(), "a locked viewport keeps the view in the session");
    s.execute("zoom", &json!({ "mode": "in" })).unwrap();
    let sheet = s.state().unwrap().view().height;
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    let doc = s.state().unwrap().doc.clone();
    s.execute("zoom", &json!({ "mode": "previous" })).unwrap();
    assert!((s.state().unwrap().view().height - sheet).abs() > 1e-9, "the sheet took its previous view");
    menu_previous(&mut s);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.state().unwrap().doc), "the locked viewport was not written");
    assert_eq!(viewport_view(&s, h), vp, "the locked viewport kept its scale");
    finish(&mut s);
}

/// The view the layout viewport keeps in the drawing: its centre and height.
fn viewport_view(s: &Session, h: Handle) -> (cadcraft_engine::geom::Vec2, f64) {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        cadcraft_doc::EntityKind::Viewport(vp) => Some((vp.view_center, vp.view_height)),
        _ => None,
    }
    .expect("the layout's viewport")
}

/// Live navigation is not a command, so the viewport's stored view is the drawing's while a routine
/// owns it: the wheel, a pinch and a double middle-click's ZOOM Extents must leave it alone, for the
/// write would join the routine's undo step. Once the routine ends they write it again.
#[test]
fn live_navigation_keeps_the_viewport_while_a_routine_owns_the_drawing() {
    let (mut s, h) = layout_session();
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("mspace", &json!({ "handle": h.hex() })).unwrap();
    assert!(s.view_writes_drawing(), "the viewport is unlocked: moving the view writes the drawing");
    let before = viewport_view(&s, h);
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    s.zoom_about(2.0, before.0).unwrap();
    s.zoom_extents().unwrap();
    assert_eq!(viewport_view(&s, h), before, "live navigation wrote the viewport under the routine");
    assert!(s.lisp_busy(), "navigation settled the routine");
    finish(&mut s);
    s.zoom_about(2.0, before.0).unwrap();
    let zoomed = viewport_view(&s, h);
    assert!(zoomed.1 < before.1, "the wheel writes the viewport once the routine ended: {zoomed:?}");
    s.zoom_extents().unwrap();
    assert_ne!(viewport_view(&s, h), zoomed, "ZOOM Extents writes the viewport once the routine ended");
}

/// Model space, paper space and a locked viewport keep the view in the session, so live navigation
/// still moves them while a routine owns the drawing.
#[test]
fn model_paper_and_locked_view_navigation_still_moves_while_a_routine_owns_the_drawing() {
    // Model space: the view is the session's.
    let (mut s, h) = layout_session();
    let model = s.state().unwrap().view().height;
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    s.zoom_about(2.0, cadcraft_engine::geom::Vec2::ZERO).unwrap();
    assert!(s.state().unwrap().view().height < model, "model space zooms while the routine owns the drawing");
    finish(&mut s);

    // Paper space: the sheet's view is the session's, and the viewport keeps its own.
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    let vp = viewport_view(&s, h);
    let paper = s.state().unwrap().view().height;
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    s.zoom_about(2.0, cadcraft_engine::geom::Vec2::ZERO).unwrap();
    assert!(s.state().unwrap().view().height < paper, "paper space zooms while the routine owns the drawing");
    assert_eq!(viewport_view(&s, h), vp, "the viewport kept its own stored view");
    finish(&mut s);

    // A locked viewport pans its sheet instead of its view: still live.
    s.execute("mspace", &json!({ "handle": h.hex() })).unwrap();
    s.execute("mview", &json!({ "option": "lock", "handles": [h.hex()], "locked": true })).unwrap();
    assert!(!s.view_writes_drawing(), "a locked viewport keeps the view in the session");
    let sheet = s.state().unwrap().view().height;
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    s.zoom_about(2.0, cadcraft_engine::geom::Vec2::ZERO).unwrap();
    assert!(s.state().unwrap().view().height < sheet, "the sheet zooms while the routine owns the drawing");
    assert_eq!(viewport_view(&s, h), vp, "the locked viewport kept its scale");
    finish(&mut s);
}

/// A command a routine pauses in (`pause`) is not an independent routine: a direct JSON U, UNDO,
/// REDO or MREDO ends that command as Esc does, as the original route did. U and UNDO then take
/// back the routine's step, the segment LINE drew before the pause; REDO and MREDO end the command
/// and leave the last step.
#[test]
fn a_programmatic_undo_ends_a_command_a_routine_paused_in() {
    let lines = |s: &Session| s.doc().unwrap().model.handles().len();
    for id in ["u", "undo", "redo", "mredo"] {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.cmdline(r#"(command "_.LINE" "0,10" "10,10" pause)"#).unwrap();
        assert!(s.running.is_some(), "{id}: the routine's LINE waits for the person: {:?}", s.prompt_text());
        assert!(s.lisp_paused_in_command(), "{id}: the routine is paused in the command");
        assert_eq!(lines(&s), 2, "{id}: the seed and the routine's first segment");
        let r = s.execute(id, &json!({})).unwrap();
        assert!(s.running.is_none() && !s.lisp_running(), "{id}: the cancelled command ended the routine: {:?}", s.log);
        if matches!(id, "u" | "undo") {
            assert_eq!(r["undone"], json!(["LISP"]), "{id}: the routine's step: {r}");
            assert_eq!(lines(&s), 1, "{id}: its LINE went with it");
        } else {
            assert_eq!(lines(&s), 2, "{id}: nothing was taken back, and the command ended");
        }
    }
}

/// Cancelling the command a routine paused in runs its `*error*` handler. A handler that yields, or
/// that asks for a point, still owns the drawing: the undo keeps its steps and that prompt as they
/// are, and takes back the routine's step once the handler has ended.
#[test]
fn an_undo_keeps_its_steps_while_the_error_handler_owns_the_drawing() {
    let lines = |s: &Session| s.doc().unwrap().model.handles().len();
    for (handler, point) in [
        (r#"(defun *error* (msg) (setq i 0) (while (< i 600000) (setq i (1+ i))))"#, false),
        (r#"(defun *error* (msg) (getpoint "Handler point: "))"#, true),
    ] {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        s.cmdline(handler).unwrap();
        s.cmdline(r#"(command "_.LINE" "0,10" "10,10" pause)"#).unwrap();
        assert!(s.lisp_paused_in_command(), "the routine is paused in the command");
        let undo = s.state().unwrap().undo.len();
        let refused = s.execute("u", &json!({})).unwrap_err();
        assert!(refused.to_string().contains("busy"), "{handler}: {refused}");
        assert!(s.running.is_none(), "the paused command was cancelled, as Esc does");
        assert!(s.lisp_running(), "the handler still owns the drawing");
        assert_eq!(s.state().unwrap().undo.len(), undo, "no step was taken or added");
        assert_eq!(lines(&s), 2, "the routine's segment was not taken back");
        if point {
            assert!(s.prompt_text().contains("Handler point"), "the handler's prompt is untouched: {}", s.prompt_text());
            s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(1.0, 1.0))).unwrap();
        } else {
            assert!(s.lisp_busy(), "the handler gave the interface a frame");
            for _ in 0..100 {
                if !s.lisp_running() {
                    break;
                }
                s.lisp_tick();
            }
        }
        assert!(!s.lisp_running(), "the handler finished: busy={} prompt={:?} log={:?}", s.lisp_busy(), s.prompt_text(), s.log);
        let r = s.execute("u", &json!({})).unwrap();
        assert_eq!(r["undone"], json!(["LISP"]), "the routine's step is taken back now: {r}");
        assert_eq!(lines(&s), 1);
    }
}

/// A `getpoint` with a command still running is not a `pause`: the routine waits for its own
/// input, which is not the undo routes' to answer or cancel. The undo is refused, and the prompt,
/// the command and the steps stay as they are.
#[test]
fn an_undo_does_not_take_a_getpoint_for_a_pause() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.cmdline(r#"(progn (command "_.LINE" "0,0" pause) (getpoint "Routine point: ") (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command(), "the routine is paused in LINE: {:?}", s.prompt_text());
    let lines = |s: &Session| s.doc().unwrap().model.handles().len();
    let undo = s.state().unwrap().undo.len();
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(5.0, 0.0))).unwrap();
    let before = lines(&s);
    assert!(s.running.is_some(), "LINE still runs: {:?}", s.prompt_text());
    assert!(s.lisp_running() && !s.lisp_busy() && !s.lisp_paused_in_command(), "the routine waits at its own point");
    let prompt = s.prompt_text();
    assert!(prompt.contains("Routine point"), "{prompt}");
    let refused = s.execute("u", &json!({})).unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!(s.prompt_text(), prompt, "the routine's prompt is untouched");
    assert!(s.running.is_some() && s.lisp_running(), "the command and the routine still wait");
    assert_eq!(s.state().unwrap().undo.len(), undo, "no step was taken or added");
    assert_eq!(lines(&s), before, "nothing was drawn or taken back");
}

// ---------- BSAVE and the host's history ----------

/// BSAVE composes the Block Editor's partly edited block into the drawing and pushes the host's
/// history entry, so it changes what the drawing holds and the steps U takes with no undo step of its
/// own: an outside BSAVE must not save under a routine that owns the drawing. The routine's own Block
/// Save, and an ordinary one after it, still save.
#[test]
fn bsave_cannot_save_a_block_while_a_routine_owns_the_drawing() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = handles(&s)[0];
    s.execute("block", &json!({ "name": "K", "base": [0, 0], "handles": [h.hex()], "keep": "delete" })).unwrap();
    s.execute("bedit", &json!({ "name": "K" })).unwrap();
    assert!(s.state().unwrap().block_edit.is_some(), "the Block Editor is open");
    // A partly edited block: a line the last BSAVE did not save.
    s.execute("line", &json!({ "points": [[0, 3], [3, 3]] })).unwrap();
    assert!(s.state().unwrap().block_unsaved(), "the edit is not saved yet");
    let host_history = |s: &Session| s.state().unwrap().block_edit.as_ref().map_or(0, |be| be.host.undo.len());
    let block_len = |s: &Session| s.state().unwrap().drawing().block("K").unwrap().entities.len();
    let history = host_history(&s);
    let saved_len = block_len(&s);
    let editor_saved = s.state().unwrap().block_edit.as_ref().unwrap().saved.clone();
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    let refused = s.execute("bsave", &json!({})).unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    let refused = s.start("bsave").unwrap_err();
    assert!(refused.to_string().contains("busy"), "typed: {refused}");
    assert_eq!(host_history(&s), history, "no host history entry was pushed");
    assert_eq!(block_len(&s), saved_len, "the refused save did not reach the block");
    assert!(std::sync::Arc::ptr_eq(&editor_saved, &s.state().unwrap().block_edit.as_ref().unwrap().saved), "the block was not saved");
    assert!(s.state().unwrap().block_unsaved(), "the part-saved edit is still unsaved");
    assert!(s.lisp_busy(), "the routine still owns the drawing");
    finish(&mut s);
    // An ordinary Block Save after the routine saves the block as it is, one host history entry of
    // the drawing's own (the editor's undo does not hold it).
    let editor_undo = s.state().unwrap().undo.len();
    s.execute("bsave", &json!({})).unwrap();
    assert_eq!(host_history(&s), history + 1, "BSAVE pushes the host's history entry");
    assert_eq!(s.state().unwrap().undo.len(), editor_undo, "the save is not a step of the editor's own");
    assert!(!s.state().unwrap().block_unsaved(), "the block is saved");
    assert!(block_len(&s) > saved_len, "the block the drawing keeps grew with the edits");
    // A routine's own Block Save is the routine's input: it still saves.
    let history = host_history(&s);
    s.cmdline(r#"(progn (command "_.LINE" '(0 6) '(6 6) "") (command "_.BSAVE") (princ))"#).unwrap();
    assert!(!s.lisp_running(), "the routine finished: {:?}", s.log);
    assert_eq!(host_history(&s), history + 1, "the routine's own BSAVE saved the block");
    assert!(!s.state().unwrap().block_unsaved(), "the block is saved");
}

// ---------- BSAVEAS, BCLOSE and the host's history ----------

/// A Block Editor session on block `K`, with one edit the last BSAVE did not save yet.
fn block_editor_with_an_edit() -> Session {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = handles(&s)[0];
    s.execute("block", &json!({ "name": "K", "base": [0, 0], "handles": [h.hex()], "keep": "delete" })).unwrap();
    s.execute("bedit", &json!({ "name": "K" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 3], [3, 3]] })).unwrap();
    assert!(s.state().unwrap().block_unsaved(), "the edit is not saved yet");
    s
}

/// The Block Editor's saves as the host's history holds them.
fn host_undo_len(s: &Session) -> usize {
    s.state().unwrap().block_edit.as_ref().map_or(0, |be| be.host.undo.len())
}

/// The entities of a block the host drawing keeps.
fn block_entities(s: &Session, name: &str) -> usize {
    s.state().unwrap().drawing().block(name).map_or(0, |b| b.entities.len())
}

/// BSAVEAS writes the edited block into the drawing under another name, and BCLOSE with `save`
/// writes it into the block it leaves: neither may run while a routine owns the drawing, where the
/// write would join the routine's step. Opening, switching or closing the Block Editor while a
/// routine yields on its own also swaps the workspace and undo stack, so those are refused too.
/// The refused requests change nothing, the routine keeps its frame, and its own save still works.
/// BEDIT's check writes nothing and still runs; a switch that would have to save is refused, and
/// one the command cannot make without `save` keeps its own validation answer.
#[test]
fn bsaveas_and_a_saving_bclose_cannot_write_the_block_while_a_routine_owns_the_drawing() {
    let mut s = block_editor_with_an_edit();
    let history = host_undo_len(&s);
    let saved_len = block_entities(&s, "K");
    let saved = s.state().unwrap().block_edit.as_ref().unwrap().saved.clone();
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    for (id, params) in [("bsaveas", json!({ "name": "Second" })), ("bclose", json!({ "save": true }))] {
        let refused = s.execute(id, &params).unwrap_err();
        assert!(refused.to_string().contains("busy"), "{id}: {refused}");
        let refused = s.start(id).unwrap_err();
        assert!(refused.to_string().contains("busy"), "{id} typed: {refused}");
    }
    assert!(s.state().unwrap().drawing().block("Second").is_none(), "BSAVEAS made no block");
    assert_eq!(block_entities(&s, "K"), saved_len, "the block kept what BSAVE saved");
    assert!(s.state().unwrap().block_edit.is_some(), "the editor stayed open");
    assert!(s.state().unwrap().block_unsaved(), "the edit is still not saved");
    assert!(std::sync::Arc::ptr_eq(&saved, &s.state().unwrap().block_edit.as_ref().unwrap().saved), "the saved block is unchanged");
    assert_eq!(host_undo_len(&s), history, "no host history entry was pushed");
    // Checking a switch writes nothing, so it still runs; one that would have to save first is
    // refused, and one with no `save` answer keeps the command's own validation.
    let checked = s.execute("bedit", &json!({ "name": "Second", "create": true, "check": true })).unwrap();
    assert_eq!(checked["checked"], json!(true), "the switch was only checked");
    assert!(s.state().unwrap().drawing().block("Second").is_none(), "checking made no block");
    let unsaved = s.execute("bedit", &json!({ "name": "Second", "create": true })).unwrap_err();
    assert!(unsaved.to_string().contains("changes not saved"), "the command's validation still answers: {unsaved}");
    let refused = s.execute("bedit", &json!({ "name": "Second", "create": true, "save": true })).unwrap_err();
    assert!(refused.to_string().contains("busy"), "a switch that saves is busy: {refused}");
    let refused = s.execute("bedit", &json!({ "name": "Second", "create": true, "save": false })).unwrap_err();
    assert!(refused.to_string().contains("busy"), "a switch that discards is busy: {refused}");
    assert!(s.state().unwrap().block_unsaved(), "the refused switch saved nothing");
    assert_eq!(host_undo_len(&s), history);
    finish(&mut s);
    // The routine ended with the edit still unsaved: BSAVEAS writes it now, into the host history.
    s.execute("bsaveas", &json!({ "name": "Second" })).unwrap();
    assert_eq!(host_undo_len(&s), history + 1, "BSAVEAS pushes the host's history entry");
    assert!(block_entities(&s, "Second") > saved_len, "the new block has the edit");
    assert!(!s.state().unwrap().block_unsaved(), "the edit is saved");
}

/// Discarding writes nothing into the block, but closing the editor still swaps the drawing and
/// its history: BCLOSE `{"save": false}` is refused while a routine yields on its own, and a
/// discard after the routine ends restores the host without the editor's step on its history.
#[test]
fn bclose_discard_cannot_swap_the_editor_while_a_routine_owns_the_drawing() {
    use cadcraft_engine::EngineError;
    let mut s = block_editor_with_an_edit();
    let saved_host = s.state().unwrap().block_edit.as_ref().unwrap().host.doc.clone();
    let host_history = host_undo_len(&s);
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    assert!(s.state().unwrap().block_unsaved(), "the routine drew before giving the interface a frame");
    assert!(
        matches!(s.execute("bclose", &json!({ "save": false })), Err(EngineError::Busy(_))),
        "a discard may not swap the editor for the host while a routine owns the drawing"
    );
    assert!(s.state().unwrap().block_edit.is_some(), "the editor stayed open");
    assert!(s.state().unwrap().block_unsaved(), "the routine's edit is still in the editor");
    finish(&mut s);
    let closed = s.execute("bclose", &json!({ "save": false })).unwrap();
    assert_eq!(closed["saved"], json!(false), "nothing was saved on the way out");
    assert!(s.state().unwrap().block_edit.is_none(), "the editor closed");
    assert!(std::sync::Arc::ptr_eq(&saved_host, &s.state().unwrap().doc), "discard brings back the host drawing");
    assert_eq!(s.state().unwrap().undo.len(), host_history, "the routine's end did not push the editor drawing onto the host's history");
}

/// An outside BEDIT or BCLOSE may not swap the Block Editor workspace during a yield in a
/// command the routine itself runs (here its LINE): only the routine's own editor command is an
/// exception, not any routine-started command that happens to be running.
#[test]
fn review_outside_bedit_and_bclose_refuse_during_a_routine_owned_line_yield() {
    use cadcraft_engine::EngineError;
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let h = handles(&s)[0];
    s.execute("block", &json!({"name": "K", "base": [0, 0], "handles": [h.hex()], "keep": "delete"})).unwrap();
    assert_eq!(block_entities(&s, "K"), 1);
    let routine = r#"(progn (command "_.LINE" "0,0")
        (setq i 0) (while (< i 600000) (setq i (1+ i)))
        (command "10,10" "") (princ))"#;
    s.cmdline(routine).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    assert!(s.running.as_ref().is_some_and(|r| r.id == "line"), "the routine's LINE runs while it yields");
    let refused = s.execute("bedit", &json!({"name": "K"})).unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert!(s.state().unwrap().block_edit.is_none(), "the outside BEDIT did not open");
    finish(&mut s);
    assert!(s.running.is_none() && !s.lisp_running(), "the routine finished");
    s.execute("bedit", &json!({"name": "K"})).unwrap();
    assert_eq!(block_entities(&s, "K"), 1, "the routine's LINE stayed in the host, not in K");
    assert_eq!(s.state().unwrap().block_editor(), Some("K"));
    drop(s);

    let mut s = block_editor_with_an_edit();
    let routine = r#"(progn (command "_.LINE" "0,5")
        (setq i 0) (while (< i 600000) (setq i (1+ i)))
        (command "10,5" "") (princ))"#;
    s.cmdline(routine).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    assert!(s.running.as_ref().is_some_and(|r| r.id == "line"), "the routine's LINE runs while it yields");
    assert!(
        matches!(s.execute("bclose", &json!({"save": false})), Err(EngineError::Busy(_))),
        "an outside BCLOSE may not close the editor during a yield in the routine's LINE"
    );
    assert!(s.state().unwrap().block_edit.is_some(), "the editor stayed open");
    finish(&mut s);
    assert!(s.state().unwrap().block_edit.is_some(), "the routine finished in the editor");
}

/// Opening or closing the Block Editor while a routine yields on its own swaps the workspace
/// under the routine: `lisp_end` would then push the editor's drawing onto the host's undo
/// stack (or the host's onto the editor's) and U would replace the wrong drawing's model. Opening
/// a new editor and closing an open one are refused until the routine ends; a routine's own
/// command is not refused.
#[test]
fn review_bedit_and_bclose_refuse_while_a_routine_yields_on_its_own() {
    use cadcraft_engine::EngineError;
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = handles(&s)[0];
    s.execute("block", &json!({ "name": "K", "base": [0, 0], "handles": [h.hex()], "keep": "delete" })).unwrap();
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    let host = s.state().unwrap().doc.clone();
    let refused = s.execute("bedit", &json!({ "name": "K" })).unwrap_err();
    assert!(refused.to_string().contains("busy"), "opening the editor under a yielding routine is busy: {refused}");
    assert!(s.state().unwrap().block_edit.is_none(), "the editor did not open");
    assert!(std::sync::Arc::ptr_eq(&host, &s.state().unwrap().doc), "the host drawing stayed active");
    assert!(s.lisp_busy(), "the refused open left the routine yielding");
    finish(&mut s);

    // With the routine ended, opening the editor works. Closing it under a new yielding routine
    // is refused, and the host's undo stack is untouched.
    let host_after_routine = s.state().unwrap().doc.clone();
    s.execute("bedit", &json!({ "name": "K" })).unwrap();
    assert_eq!(s.state().unwrap().block_editor(), Some("K"));
    let host_history = host_undo_len(&s);
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    let editor = s.state().unwrap().doc.clone();
    assert!(matches!(s.execute("bclose", &json!({ "save": false })), Err(EngineError::Busy(_))));
    assert_eq!(s.state().unwrap().block_editor(), Some("K"), "the editor stayed open");
    assert!(std::sync::Arc::ptr_eq(&editor, &s.state().unwrap().doc), "the editor drawing stayed active");
    assert_eq!(host_undo_len(&s), host_history, "no host history entry was pushed");
    finish(&mut s);
    s.execute("bclose", &json!({ "save": false })).unwrap();
    assert!(s.state().unwrap().block_edit.is_none());
    assert!(std::sync::Arc::ptr_eq(&host_after_routine, &s.state().unwrap().doc), "discard restored the host drawing, not the block's contents");

    // The routine's own BCLOSE still closes the editor (its save or discard is its own step).
    let mut s = block_editor_with_an_edit();
    s.cmdline(r#"(progn (command "_.BCLOSE" pause) (princ))"#).unwrap();
    assert!(s.prompt_text().contains("Save changes"), "{}", s.prompt_text());
    s.cmdline("No").unwrap();
    finish(&mut s);
    assert!(s.state().unwrap().block_edit.is_none(), "the routine's own BCLOSE closed the editor: {:?}", s.log);
}

// ---------- a person's own command at a clean keyword wait ----------

/// The y of the seed line's start point.
fn line_y(s: &Session, h: Handle) -> f64 {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        cadcraft_doc::EntityKind::Line(l) => Some(l.a.y),
        _ => None,
    }
    .expect("the seed line")
}

/// A routine waiting at its `getkword` takes no point, number or text, so a person's own undoable
/// drawing command may run beside it: the prompt waits untouched, the command's input is its own,
/// and it records a separate undo step. The routine's keyword still answers it afterwards, and U
/// takes back the routine's work first, then the person's command.
#[test]
fn a_move_at_a_clean_keyword_wait_is_its_own_step_and_keeps_the_prompt() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 2], [10, 2]] })).unwrap();
    let h = handles(&s)[0];
    let undo = s.state().unwrap().undo.len();
    s.cmdline(r#"(progn (initget "Forward") (getkword "Direction: ") (command "_.LINE" '(3 8) '(9 8) "") (princ))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine waits at its keyword: {:?}", s.prompt_text());
    assert!(s.lisp_keyword_wait(), "the wait takes only its keyword");
    let prompt = s.prompt_text();
    s.execute("move", &json!({ "handles": [h.hex()], "delta": [0, 3] })).unwrap();
    assert_eq!(s.prompt_text(), prompt, "the routine's keyword prompt is untouched");
    assert!((line_y(&s, h) - 5.0).abs() < 1e-9, "MOVE moved the line");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "MOVE is an undo step of its own");
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "MOVE drew nothing else");
    assert!(s.lisp_running(), "the routine still waits for its keyword");
    s.cmdline("Forward").unwrap();
    assert!(!s.lisp_running(), "the keyword finished the routine: {:?}", s.log);
    assert_eq!(s.doc().unwrap().model.handles().len(), 2, "the routine drew its line");
    assert_eq!(s.state().unwrap().undo.len(), undo + 2, "the routine is one step of its own");
    s.cmdline("U").unwrap();
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "U takes the routine's line, not the move");
    assert!((line_y(&s, h) - 5.0).abs() < 1e-9, "the moved line stays moved");
    s.cmdline("U").unwrap();
    assert!((line_y(&s, h) - 2.0).abs() < 1e-9, "the next U takes the move back");
}

/// The command line that names a person's own undoable command at a clean keyword wait is that
/// command's input as a whole: none of its tokens reaches the routine's prompt.
#[test]
fn a_typed_move_at_a_clean_keyword_wait_takes_the_whole_line() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 2], [10, 2]] })).unwrap();
    let h = handles(&s)[0];
    let undo = s.state().unwrap().undo.len();
    s.cmdline(r#"(progn (initget "Move") (setq picked (getkword "Direction: ")) (princ))"#).unwrap();
    assert!(s.lisp_keyword_wait(), "the routine waits at its keyword: {:?}", s.prompt_text());
    let prompt = s.prompt_text();
    s.cmdline("MOVE ALL  0,0 0,3").unwrap();
    assert_eq!(s.prompt_text(), prompt, "the line was MOVE's, not the routine's");
    assert!((line_y(&s, h) - 5.0).abs() < 1e-9, "MOVE moved the line");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "MOVE is an undo step of its own");
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine still waits for its keyword");
    s.cmdline("Move").unwrap();
    assert!(!s.lisp_running(), "the keyword finished the routine: {:?}", s.log);
    assert_eq!(cadcraft_engine::lisp::value::to_text(&s.lisp_var("PICKED"), true), "\"Move\"");
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "the read-only routine records no step for MOVE");
    s.cmdline("U").unwrap();
    assert!((line_y(&s, h) - 2.0).abs() < 1e-9, "the first U takes back the move");

    // Esc at a command started there cancels that command only: the routine still waits.
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 2], [10, 2]] })).unwrap();
    s.cmdline(r#"(progn (initget "Forward") (getkword "Direction: ") (princ))"#).unwrap();
    let prompt = s.prompt_text();
    s.cmdline("MOVE").unwrap();
    assert!(s.running.is_some(), "MOVE waits for its selection: {:?}", s.prompt_text());
    s.cancel();
    assert!(s.running.is_none(), "Esc cancelled MOVE");
    assert_eq!(s.prompt_text(), prompt, "the routine waits at its keyword again");
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine was not cancelled");
}

#[test]
fn an_internal_command_error_restores_the_waiting_keyword_prompt() {
    use cadcraft_engine::{Accept, EngineError, Input, Interactive, Prompt, Result, Step};

    struct FailingMove;
    impl Interactive for FailingMove {
        fn name(&self) -> &'static str {
            "MOVE"
        }
        fn prompt(&self, _: &Session) -> Prompt {
            Prompt::new("Move input", Accept::TEXT)
        }
        fn input(&mut self, _: &mut Session, _: Input) -> Result<Step> {
            Err(EngineError::Internal("move".into(), "synthetic command failure".into()))
        }
    }

    let mut s = Session::new();
    s.cmdline(r#"(progn (initget "Go") (setq picked (getkword "Direction: ")) (princ))"#).unwrap();
    let prompt = s.prompt_text();
    let undo = s.state().unwrap().undo.len();
    s.start("move").unwrap();
    s.running.as_mut().unwrap().machine = Box::new(FailingMove);
    assert!(matches!(s.input(Input::Enter), Err(EngineError::Internal(_, _))));
    assert!(s.running.is_none(), "MOVE ended on the internal error");
    assert_eq!(s.prompt_text(), prompt, "the keyword prompt came back");
    assert!(s.lisp_running() && !s.lisp_busy());
    s.cmdline("Go").unwrap();
    assert!(!s.lisp_running());
    assert_eq!(s.state().unwrap().undo.len(), undo, "the failed command and read-only routine took no step");
}

#[test]
fn a_named_view_cannot_change_the_space_of_a_waiting_routine() {
    for in_viewport in [false, true] {
        let (mut s, _) = layout_session();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("view", &json!({ "option": "save", "name": "Paper", "layerSnapshot": false })).unwrap();
        if in_viewport {
            s.execute("mspace", &json!({})).unwrap();
        } else {
            s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
        }
        let space = s.layout_space();
        let viewport = s.state().unwrap().mspace;
        assert_eq!(viewport.is_some(), in_viewport);
        s.cmdline(r#"(progn (initget "Forward") (getkword "Direction: ") (princ))"#).unwrap();
        let prompt = s.prompt_text();
        let undo = s.state().unwrap().undo.len();
        let restore = json!({ "option": "restore", "name": "Paper" });
        assert!(matches!(s.execute("view", &restore), Err(cadcraft_engine::EngineError::Busy(_))));
        assert_eq!(s.prompt_text(), prompt);
        s.cmdline("VIEW Restore Paper").unwrap();
        assert!(s.running.is_some(), "the VIEW command can still take a view name");
        s.cancel();
        assert_eq!(s.prompt_text(), prompt);
        assert_eq!(s.layout_space(), space);
        assert_eq!(s.state().unwrap().mspace, viewport);
        assert_eq!(s.state().unwrap().undo.len(), undo);
        s.cmdline("Forward").unwrap();
        s.execute("view", &restore).unwrap();
        assert_eq!(s.layout_space().layout(), Some("Layout1"));
        assert!(s.state().unwrap().mspace.is_none());
    }
}

#[test]
fn a_move_cannot_interrupt_a_keyword_wait_after_the_routine_changes_the_drawing() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 2], [10, 2]] })).unwrap();
    let handle = handles(&s)[0];
    let undo = s.state().unwrap().undo.len();
    s.cmdline(r#"(progn (command "_.LINE" '(3 8) '(9 8) "") (initget "Forward") (getkword "Direction: ") (princ))"#).unwrap();
    let prompt = s.prompt_text();
    let refused = s.execute("move", &json!({ "handles": [handle.hex()], "delta": [0, 3] })).unwrap_err();
    assert!(matches!(refused, cadcraft_engine::EngineError::Busy(_)), "{refused}");
    assert_eq!(s.prompt_text(), prompt);
    assert!((line_y(&s, handle) - 2.0).abs() < 1e-9, "the line stays in place");
    assert_eq!(s.state().unwrap().undo.len(), undo, "the routine still holds its step");
    s.cmdline("Forward").unwrap();
    s.cmdline("U").unwrap();
    assert_eq!(handles(&s), vec![handle], "one U takes back only the routine's line");
}

/// The same MOVE is refused where the routine owns input that is not a clean keyword wait: a point
/// prompt, a keyword point prompt, the command it paused in, and its `*error*` handler's keyword
/// prompt. Nothing runs: the prompt, the drawing and the steps stay as they were.
#[test]
fn only_a_clean_keyword_wait_lets_a_person_command_run() {
    fn refused(s: &mut Session, h: Handle) {
        let before = s.state().unwrap().doc.clone();
        let undo = s.state().unwrap().undo.len();
        let prompt = s.prompt_text();
        let refused = s.execute("move", &json!({ "handles": [h.hex()], "delta": [0, 3] })).unwrap_err();
        assert!(refused.to_string().contains("busy"), "{prompt}: {refused}");
        let typed = s.cmdline("MOVE ALL  0,0 0,3").unwrap_err();
        assert!(typed.to_string().contains("busy"), "{prompt}: {typed}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.state().unwrap().doc), "{prompt}: the drawing was not written");
        assert_eq!(s.state().unwrap().undo.len(), undo, "{prompt}: no step was recorded");
        assert_eq!(s.prompt_text(), prompt, "{prompt}: the prompt is untouched");
    }
    // A point prompt.
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = handles(&s)[0];
    s.cmdline(r#"(progn (setq p (getpoint "Point: ")) (princ))"#).unwrap();
    assert!(!s.lisp_keyword_wait(), "a point is not a keyword");
    refused(&mut s, h);
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(5.0, 5.0))).unwrap();
    assert!(!s.lisp_running(), "the point answered the routine: {:?}", s.log);

    // A getpoint prompt with keywords takes a point or its keyword, not a command.
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = handles(&s)[0];
    s.cmdline(r#"(progn (initget "Close") (setq p (getpoint "Point: ")) (princ))"#).unwrap();
    assert!(!s.lisp_keyword_wait(), "a point prompt with keywords is not a keyword wait");
    refused(&mut s, h);
    s.cmdline("Close").unwrap();
    assert!(!s.lisp_running(), "the keyword answered the routine: {:?}", s.log);
    assert_eq!(cadcraft_engine::lisp::value::to_text(&s.lisp_var("P"), true), "\"Close\"", "the routine's answer is its keyword");

    // The command the routine paused in.
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = handles(&s)[0];
    s.cmdline(r#"(progn (command "_.LINE" "0,10" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command(), "the routine is paused in LINE: {:?}", s.prompt_text());
    assert!(!s.lisp_keyword_wait(), "the command's prompt is not the routine's keyword wait");
    refused(&mut s, h);
    s.cancel();
    s.cancel();

    // The routine's `*error*` handler, waiting at a keyword prompt of its own.
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = handles(&s)[0];
    s.cmdline(r#"(defun *error* (msg) (initget "Okay") (getkword "Handler: "))"#).unwrap();
    s.cmdline(r#"(command "_.LINE" "0,10" "10,10" pause)"#).unwrap();
    assert!(s.lisp_paused_in_command(), "the routine is paused in LINE");
    let undo = s.execute("u", &json!({})).unwrap_err();
    assert!(undo.to_string().contains("busy"), "{undo}");
    assert!(s.lisp_running() && !s.lisp_busy(), "the handler waits for its keyword: {:?}", s.prompt_text());
    assert!(s.prompt_text().contains("Handler"), "{}", s.prompt_text());
    assert!(!s.lisp_keyword_wait(), "a handler's keyword prompt is not the routine's own wait");
    refused(&mut s, h);
    s.input(cadcraft_engine::Input::Keyword("Okay".into())).unwrap();
    assert!(!s.lisp_running(), "the handler took the keyword and finished: {:?}", s.log);
}

#[test]
fn a_transparent_drawing_change_cannot_nest_in_a_paused_routines_command() {
    let mut s = Session::new();
    s.cmdline(r#"(command "_.LINE" "0,0" pause)"#).unwrap();
    assert!(s.lisp_paused_in_command());
    let prompt = s.prompt_text();
    let started = s.commands_started;
    let result = s.start("'setvar");
    assert!(matches!(result, Err(cadcraft_engine::EngineError::Busy(_))), "{result:?}");
    assert!(s.lisp_paused_in_command());
    assert_eq!(s.prompt_text(), prompt);
    assert_eq!(s.commands_started, started);
}

/// A typed ZOOM takes its mode from the line, and Previous puts back a view whose twist the Model
/// tab keeps in the drawing with no undo step of its own: the whole line is refused at a routine's
/// prompt, so its second token cannot answer the routine, and at the prompt of the command the
/// routine is paused in, where it could cancel that command. The routine keeps its prompt and its
/// history, and a point or keyword still answers it.
#[test]
fn a_typed_zoom_previous_cannot_take_a_routines_prompt() {
    let mut s = twisted_model_session();
    let history = s.state().unwrap().view_history.len();
    s.cmdline(r#"(progn (initget "Previous") (setq answer (getpoint "Point: ")) (princ))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine waits at its getpoint: {:?}", s.prompt_text());
    let prompt = s.prompt_text();
    let refused = s.cmdline("ZOOM Previous").unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!(s.prompt_text(), prompt, "the routine's prompt is untouched");
    assert!(s.lisp_running(), "the routine still waits for its point");
    assert_eq!(s.state().unwrap().view_history.len(), history, "the history was not popped");
    // The keyword is still the prompt's answer, as a point would be.
    s.cmdline("Previous").unwrap();
    assert!(!s.lisp_running(), "the keyword answered the routine: {:?}", s.log);
    assert_eq!(s.state().unwrap().view_history.len(), history, "no previous view was put back");

    // The same line at the prompt of the command the routine is paused in.
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.cmdline(r#"(progn (command "_.LINE" "0,10" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command(), "the routine is paused in LINE: {:?}", s.prompt_text());
    let prompt = s.prompt_text();
    let refused = s.cmdline("ZOOM Previous").unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!(s.prompt_text(), prompt, "LINE's prompt is untouched");
    assert!(s.running.is_some() && s.lisp_paused_in_command(), "the routine's LINE still waits");
    // The prompt's own input still reaches it: a point draws the segment LINE waits for.
    let lines = |s: &Session| s.doc().unwrap().model.handles().len();
    let before = lines(&s);
    s.cmdline("10,20").unwrap();
    assert_eq!(lines(&s), before + 1, "LINE took the point: {:?}", s.log);
    s.cancel();
    s.cancel();

    let mut s = twisted_model_session();
    s.cmdline(r#"(progn (initget "Zoom") (setq answer (getpoint "Point: ")) (princ))"#).unwrap();
    let prompt = s.prompt_text();
    let refused = s.cmdline("ZOOM 4,5").unwrap_err();
    assert!(matches!(refused, cadcraft_engine::EngineError::Busy(_)), "{refused}");
    assert_eq!(s.prompt_text(), prompt, "the multi-token command line supplied no answer");
    s.cmdline("Zoom").unwrap();
    assert!(!s.lisp_running(), "the bare keyword still answered the routine");
    assert_eq!(cadcraft_engine::lisp::value::to_text(&s.lisp_var("ANSWER"), true), "\"Zoom\"");
}

/// The guard reads the prompt's own answers first, so it refuses no command line that is one: a
/// point at a getpoint prompt, a distance at the command a routine paused in, free text at a
/// `getstring`, and a file name, a command's name included, at a `getfiled`.
#[test]
fn the_guard_keeps_the_answers_the_prompt_takes() {
    // A point answers the routine's getpoint and it draws.
    let mut s = Session::new();
    s.cmdline(r#"(progn (setq p (getpoint "Point: ")) (command "_.LINE" '(0 5) '(5 5) "") (princ))"#).unwrap();
    assert!(s.lisp_running());
    s.cmdline("5,5").unwrap();
    assert!(!s.lisp_running(), "the point answered the routine: {:?}", s.log);
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "the routine drew its line");

    // A distance is the paused command's next point.
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.cmdline(r#"(progn (command "_.LINE" "0,10" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command());
    let lines = |s: &Session| s.doc().unwrap().model.handles().len();
    let before = lines(&s);
    s.cmdline("1").unwrap();
    assert_eq!(lines(&s), before + 1, "the distance was LINE's point: {:?}", s.log);
    s.cancel();
    s.cancel();

    // Free text is the routine's answer, a command's name included.
    let mut s = Session::new();
    s.cmdline(r#"(getstring "Text: ")"#).unwrap();
    s.cmdline("LINE").unwrap();
    assert!(!s.lisp_running(), "GETSTRING took LINE as its text: {:?}", s.log);

    // So is a file name at `getfiled`, which now takes a text answer.
    let mut s = Session::new();
    s.cmdline(r#"(setq name (getfiled "Name: " "" "lsp" 33))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "the file prompt waits: {:?}", s.prompt_text());
    s.cmdline("LINE").unwrap();
    assert!(!s.lisp_running(), "GETFILED took LINE as its name: {:?}", s.log);
    assert_eq!(cadcraft_engine::lisp::value::to_text(&s.lisp_var("NAME"), true), "\"LINE.lsp\"", "the file name is the routine's value");
}

/// Blocks K and J, and the Block Editor on K with an edit not saved yet; K's saved object count.
fn editing_k_beside_j() -> (Session, usize) {
    let mut s = Session::new();
    for name in ["K", "J"] {
        s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        let h = *handles(&s).last().unwrap();
        s.execute("block", &json!({ "name": name, "base": [0, 0], "handles": [h.hex()], "keep": "delete" })).unwrap();
    }
    s.execute("bedit", &json!({ "name": "K" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 3], [3, 3]] })).unwrap();
    let saved = block_entities(&s, "K");
    (s, saved)
}

/// BEDIT started while a routine yields learns at its "Save changes?" prompt that the switch
/// would save the block it leaves: that writes the drawing with no undo step of its own, so the
/// answer is refused as BEDIT `{"save": true}` is, and the edit stays in the editor.
#[test]
fn bedit_started_while_a_routine_yields_cannot_save_the_block_it_leaves() {
    let (mut s, saved_before) = editing_k_beside_j();
    s.cmdline(YIELDING).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    s.start("bedit").unwrap();
    s.cmdline("J").unwrap();
    assert!(s.prompt_text().contains("Save changes"), "{}", s.prompt_text());
    s.cmdline("Yes").unwrap();
    assert!(s.log.last().is_some_and(|l| l.contains("busy")), "the answer was refused: {:?}", s.log);
    assert!(s.prompt_text().contains("Save changes"), "BEDIT still asks: {}", s.prompt_text());
    s.cancel();
    assert_eq!(s.state().unwrap().block_editor(), Some("K"), "the editor stayed on its block");
    assert!(s.state().unwrap().block_unsaved(), "the edit is still not saved");
    assert_eq!(block_entities(&s, "K"), saved_before, "the block it would leave was not written");
    finish(&mut s);
}

/// The routine's own BEDIT, paused at "Save changes?", still saves the block it leaves when the
/// person answers Yes: that save is part of the routine's step.
#[test]
fn a_routines_own_bedit_paused_for_the_answer_saves_the_block_it_leaves() {
    let (mut s, saved_before) = editing_k_beside_j();
    s.cmdline(r#"(progn (command "_.BEDIT" "J" pause) (princ))"#).unwrap();
    assert!(s.prompt_text().contains("Save changes"), "{}", s.prompt_text());
    s.cmdline("Yes").unwrap();
    finish(&mut s);
    assert_eq!(s.state().unwrap().block_editor(), Some("J"), "the routine's BEDIT switched: {:?}", s.log);
    assert!(block_entities(&s, "K") > saved_before, "the block it left was saved: {:?}", s.log);
}

/// A BEDIT a person started while a routine yields stays theirs when the routine's `pause` later
/// waits on it: the routine's LINE words reach BEDIT's question and are refused, and the person's
/// Yes is still refused, as a save that would join the routine's step.
#[test]
fn a_routines_pause_on_a_persons_bedit_does_not_let_it_save() {
    let (mut s, saved_before) = editing_k_beside_j();
    s.cmdline(r#"(progn (setq i 0) (while (< i 600000) (setq i (1+ i))) (command "_.LINE" "0,7" pause) (princ))"#).unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    s.start("bedit").unwrap();
    s.cmdline("J").unwrap();
    assert!(s.prompt_text().contains("Save changes"), "{}", s.prompt_text());
    for _ in 0..100 {
        if !s.lisp_busy() {
            break;
        }
        s.lisp_tick();
    }
    assert!(s.lisp_paused_in_command(), "the routine's pause waits on BEDIT: {:?}", s.log);
    s.cmdline("Yes").unwrap();
    assert!(s.log.last().is_some_and(|l| l.contains("busy")), "the answer was refused: {:?}", s.log);
    assert_eq!(s.state().unwrap().block_editor(), Some("K"), "the editor stayed on its block");
    assert_eq!(block_entities(&s, "K"), saved_before, "the block it would leave was not written");
    s.cancel();
    finish(&mut s);
}

/// A BEDIT a script started while a routine waits at its own prompt is the script's, though a
/// script's command is the program's too: when the routine goes on, gives BEDIT its block and
/// pauses on it, the person's Yes is refused as it is for a person's BEDIT.
#[test]
fn a_routines_pause_on_a_scripts_bedit_does_not_let_it_save() {
    let (mut s, saved_before) = editing_k_beside_j();
    s.cmdline(r#"(progn (getstring) (command "J" pause) (princ))"#).unwrap();
    s.execute("script", &json!({ "text": "'BEDIT" })).unwrap();
    s.cmdline("continue").unwrap();
    assert!(s.lisp_paused_in_command(), "the routine's pause waits on BEDIT: {:?}", s.log);
    assert!(s.prompt_text().contains("Save changes"), "{}", s.prompt_text());
    s.cmdline("Yes").unwrap();
    assert!(s.log.last().is_some_and(|l| l.contains("busy")), "the answer was refused: {:?}", s.log);
    assert_eq!(s.state().unwrap().block_editor(), Some("K"), "the editor stayed on its block");
    assert!(s.state().unwrap().block_unsaved(), "the edit is still not saved");
    assert_eq!(block_entities(&s, "K"), saved_before, "the block it would leave was not written");
    s.cancel();
    finish(&mut s);
}

fn review_session_at_held_move() -> (Session, Handle, String) {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
    let handle = handles(&s)[0];
    s.cmdline(r#"(progn (initget "Go") (getkword "Direction: ") (princ))"#).unwrap();
    let prompt = s.prompt_text();
    s.start("move").unwrap();
    assert_eq!(s.running.as_ref().unwrap().id, "move");
    (s, handle, prompt)
}

/// Two drawings, with a routine waiting at a keyword prompt in the first and a person's MOVE at
/// its clean keyword wait holding that prompt.
fn review_held_move_in_two_drawings() -> (Session, String) {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
    s.new_drawing(false);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.cmdline(r#"(progn (initget "Go") (getkword "Direction: ") (princ))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "{}: {:?}", s.prompt_text(), s.log);
    let prompt = s.prompt_text();
    s.start("move").unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("move"));
    (s, prompt)
}

/// Two drawings where B has one line and one Undo step, A has a routine waiting at a keyword
/// prompt with a person's MOVE holding it, and A has the given `*error*` handler.
fn review_held_move_with_error_handler(handler: &str) -> Session {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
    s.new_drawing(false);
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.cmdline(&format!("(defun *error* (msg) {handler})")).unwrap();
    s.cmdline(r#"(progn (initget "Go") (getkword "Direction: ") (princ))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "{}: {:?}", s.prompt_text(), s.log);
    s.start("move").unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("move"));
    s
}

/// `drawings` drawings with a line in the first, A active, and A's `*error*` handler closing
/// the active drawing; a routine waits at a keyword prompt with MOVE holding it.
fn review_held_move_with_close_handler(drawings: usize) -> Session {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
    for _ in 1..drawings {
        s.new_drawing(false);
    }
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.cmdline(r#"(defun *error* (msg) (command "_.CLOSE") (princ))"#).unwrap();
    s.cmdline(r#"(progn (initget "Go") (getkword "Direction: ") (princ))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "{}: {:?}", s.prompt_text(), s.log);
    s.start("move").unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("move"));
    s
}

/// CLOSE names its target before the routine's handler can remove a drawing, and resolves
/// that drawing by ID afterwards: the handler closes A, and the requested target B still closes.
#[test]
fn review_close_resolves_its_target_after_a_handler_closes_a_drawing() {
    // Three drawings: close index 1 (B); handler closes active A; B is now index 0 and closes,
    // leaving C.
    let mut s = review_held_move_with_close_handler(3);
    let uids: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
    s.execute("close", &json!({"index": 1})).unwrap();
    assert!(!s.lisp_running(), "the routine ended: {:?}", s.log);
    assert_eq!(s.docs.len(), 1, "handler closed A and CLOSE closed B: {:?}", s.log);
    assert_eq!(s.docs[0].uid, uids[2], "C remains, not B");
    assert_eq!(s.active, 0);
    assert!(s.state().is_ok(), "the active drawing is valid");

    // Target A itself was closed by the handler: stop safely, leaving B and a valid active index.
    let mut s = review_held_move_with_close_handler(2);
    let uids: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
    let err = s.execute("close", &json!({"index": 0})).unwrap_err();
    assert!(err.to_string().contains("no such drawing"), "{err}");
    assert_eq!(s.docs.len(), 1, "B was not closed on the stale index");
    assert_eq!(s.docs[0].uid, uids[1]);
    assert_eq!(s.active, 0);
    assert!(s.state().is_ok(), "the active drawing is valid");

    // With A and B, closing B after the handler closed A does not panic or remove twice.
    let mut s = review_held_move_with_close_handler(2);
    s.execute("close", &json!({"index": 1})).unwrap();
    assert!(s.docs.is_empty(), "handler closed A and CLOSE closed B");
    assert_eq!(s.active, 0);
}

/// Switch, next and prev resolve the named drawing by ID after the handler removed A, and return
/// the target's actual index; if the handler removed the named target itself, they stop safely.
#[test]
fn review_switch_and_cycles_resolve_their_target_after_a_handler_closes_a_drawing() {
    let mut s = review_held_move_with_close_handler(3);
    let uids: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    assert_eq!(s.docs.len(), 2, "the handler closed A");
    assert_eq!(s.state().unwrap().uid, uids[1], "switch selected B, not C");
    assert_eq!(s.active, 0, "B is now index 0");

    let mut s = review_held_move_with_close_handler(3);
    let uids: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
    let r = s.execute("document.next", &json!({})).unwrap();
    assert_eq!(r["index"], 0, "next returns the actual index of B");
    assert_eq!(s.state().unwrap().uid, uids[1], "next selected B, not C");

    let mut s = review_held_move_with_close_handler(3);
    let uids: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
    let r = s.execute("document.prev", &json!({})).unwrap();
    assert_eq!(r["index"], 1, "prev returns the actual index of C");
    assert_eq!(s.state().unwrap().uid, uids[2], "prev selected C");

    // With A and B, switching to B after the handler closed A leaves B valid at index 0.
    let mut s = review_held_move_with_close_handler(2);
    let uids: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    assert_eq!(s.docs.len(), 1);
    assert_eq!(s.state().unwrap().uid, uids[1]);
    assert_eq!(s.active, 0);

    // Switching to A, which the handler closes, stops safely and keeps B valid.
    let mut s = review_held_move_with_close_handler(2);
    let uids: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
    let err = s.execute("document.switch", &json!({"index": 0})).unwrap_err();
    assert!(err.to_string().contains("no such drawing"), "{err}");
    assert_eq!(s.docs.len(), 1);
    assert_eq!(s.state().unwrap().uid, uids[1]);
    assert_eq!(s.active, 0);
}

/// CLOSEALL, NEW and OPEN also work after the handler removes a drawing before they finish.
#[test]
fn review_closeall_new_and_open_survive_a_handler_closing_a_drawing() {
    let mut s = review_held_move_with_close_handler(3);
    s.execute("closeall", &json!({})).unwrap();
    assert!(s.docs.is_empty(), "CLOSEALL closed the remaining drawings");
    assert_eq!(s.active, 0);
    assert!(!s.lisp_running(), "the routine ended: {:?}", s.log);

    let mut s = review_held_move_with_close_handler(3);
    let uids: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
    let r = s.execute("new", &json!({"metric": true})).unwrap();
    assert_eq!(r["index"], 2, "NEW returns its index after A was closed");
    assert_eq!(s.docs.len(), 3);
    assert_eq!(s.active, 2);
    assert_eq!((s.docs[0].uid, s.docs[1].uid), (uids[1], uids[2]), "B and C remain before the new drawing");
    assert!(s.state().is_ok());

    let mut s = review_held_move_with_close_handler(3);
    let uids: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
    let i = s.open_drawing(cadcraft_doc::Drawing::new_metric(), "Opened", None);
    assert_eq!(i, 2, "OPEN inserted after B and C");
    assert_eq!(s.docs.len(), 3);
    assert_eq!(s.active, 2);
    assert_eq!((s.docs[0].uid, s.docs[1].uid), (uids[1], uids[2]), "B and C remain before the opened drawing");
    assert_eq!(s.state().unwrap().uid, s.docs[2].uid);
}

/// A routine's `*error*` handler that waits again (here it starts LINE and pauses) must not
/// survive a drawing change: its command and the routine end in A before B becomes active, so
/// answering the old handler point cannot draw in B without an Undo step.
#[test]
fn review_switch_ends_a_waiting_error_handler_and_its_command() {
    let mut s = review_held_move_with_error_handler(r#"(command "_.LINE" "0,20" pause "") (princ)"#);
    let b_uid = s.docs[1].uid;
    let b_lines = s.docs[1].doc.model.handles().len();
    let b_undo = s.docs[1].undo.len();
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    assert!(!s.lisp_running(), "the waiting handler and its routine ended before the switch: {:?}", s.log);
    assert!(s.running.is_none(), "the handler's LINE did not survive the switch: {:?}", s.log);
    assert_eq!(s.state().unwrap().uid, b_uid);
    assert_eq!(s.doc().unwrap().model.handles().len(), b_lines, "the handler drew nothing in B");
    assert_eq!(s.state().unwrap().undo.len(), b_undo, "B's history is untouched");
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(10.0, 20.0))).unwrap();
    assert_eq!(s.doc().unwrap().model.handles().len(), b_lines, "the old handler point drew nothing in B");
    s.execute("u", &json!({})).unwrap();
    assert!(s.doc().unwrap().model.handles().is_empty(), "U takes back only B's own line");
}

/// The same waiting handler (here `getpoint`) ends on switch, close, CLOSEALL, NEW and OPEN.
#[test]
fn review_drawing_changes_end_a_waiting_error_handler() {
    for op in ["switch", "close", "closeall", "new", "open"] {
        let mut s = review_held_move_with_error_handler(r#"(getpoint "Handler point: ")"#);
        match op {
            "switch" => {
                s.execute("document.switch", &json!({"index": 1})).unwrap();
            }
            "close" => {
                s.execute("close", &json!({})).unwrap();
            }
            "closeall" => {
                s.execute("closeall", &json!({})).unwrap();
            }
            "new" => {
                s.execute("new", &json!({})).unwrap();
            }
            _ => {
                s.open_drawing(cadcraft_doc::Drawing::new_metric(), "Opened", None);
            }
        }
        assert!(!s.lisp_running(), "{op}: the waiting handler ended: {:?}", s.log);
        assert!(s.running.is_none(), "{op}: no command survived: {:?}", s.log);
        assert!(!s.prompting(), "{op}: no old prompt survived: {:?}", s.log);
        if op == "closeall" {
            s.execute("new", &json!({})).unwrap();
        }
        s.execute("line", &json!({"points": [[0, 10], [10, 20]]})).unwrap();
    }
}

/// Closing or switching drawings, CLOSEALL, NEW and OPEN end a routine whose keyword prompt a
/// person's command holds, as they end a routine waiting on its own input. Left alive it would
/// wait for a drawing that is no longer active and refuse every edit in the new one.
#[test]
fn review_drawing_changes_end_the_routine_when_a_command_holds_its_prompt() {
    // Switch to the other drawing.
    let (mut s, prompt) = review_held_move_in_two_drawings();
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    assert!(!s.lisp_running(), "switching drawings ended the routine: {:?}", s.log);
    assert!(s.running.is_none());
    assert_eq!(s.active, 1);
    assert_ne!(s.prompt_text(), prompt, "the old keyword prompt is gone");
    s.execute("line", &json!({"points": [[0, 10], [10, 20]]})).unwrap();
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "the new drawing takes edits");
    s.execute("u", &json!({})).unwrap();
    assert!(s.doc().unwrap().model.handles().is_empty(), "the edit has its own undo step");

    // Close the active drawing.
    let (mut s, _) = review_held_move_in_two_drawings();
    let other_uid = s.docs[1].uid;
    s.execute("close", &json!({})).unwrap();
    assert!(!s.lisp_running(), "closing the drawing ended the routine: {:?}", s.log);
    assert_eq!((s.docs.len(), s.active, s.state().unwrap().uid), (1, 0, other_uid));
    s.execute("line", &json!({"points": [[0, 10], [10, 20]]})).unwrap();
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "the remaining drawing takes edits");

    // Close all drawings.
    let (mut s, _) = review_held_move_in_two_drawings();
    s.execute("closeall", &json!({})).unwrap();
    assert!(!s.lisp_running(), "CLOSEALL ended the routine: {:?}", s.log);
    assert!(s.docs.is_empty());
    s.execute("new", &json!({})).unwrap();
    s.execute("line", &json!({"points": [[0, 10], [10, 20]]})).unwrap();
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "a new drawing after CLOSEALL takes edits");

    // New drawing.
    let (mut s, _) = review_held_move_in_two_drawings();
    s.execute("new", &json!({})).unwrap();
    assert!(!s.lisp_running(), "NEW ended the routine: {:?}", s.log);
    assert_eq!((s.docs.len(), s.active), (3, 2));
    s.execute("line", &json!({"points": [[0, 10], [10, 20]]})).unwrap();
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "the new drawing takes edits");

    // Open drawing (the same `end_running` as OPEN uses).
    let (mut s, _) = review_held_move_in_two_drawings();
    let i = s.open_drawing(cadcraft_doc::Drawing::new_metric(), "Opened", None);
    assert!(!s.lisp_running(), "OPEN ended the routine: {:?}", s.log);
    assert_eq!((i, s.active), (2, 2));
    s.execute("line", &json!({"points": [[0, 10], [10, 20]]})).unwrap();
    assert_eq!(s.doc().unwrap().model.handles().len(), 1, "the opened drawing takes edits");
}

#[test]
fn review_interactive_replacements_keep_the_held_command() {
    use cadcraft_engine::{EngineError, Result};
    let attempts: [fn(&mut Session, Handle) -> Result<()>; 4] = [
        |s, handle| s.start_grip_edit(&[(handle, 0)]),
        |s, _| s.start_paste_table("one\ttwo\nthree\tfour", None),
        |s, _| s.start("zoom"),
        |s, _| s.start("zoom"),
    ];
    for (index, start) in attempts.into_iter().enumerate() {
        let (mut s, handle, keyword_prompt) = review_session_at_held_move();
        if index == 3 {
            s.start("'pan").unwrap();
            assert_eq!(s.running.as_ref().unwrap().id, "pan");
        }
        let prompt = s.prompt_text();
        assert!(matches!(start(&mut s, handle), Err(EngineError::Busy(_))), "{index}: {}", s.prompt_text());
        assert_eq!(s.prompt_text(), prompt, "a refused replacement kept its existing prompt");
        s.cancel();
        assert!(s.running.is_none());
        assert_eq!(s.prompt_text(), keyword_prompt);
        assert!(s.lisp_running());
        s.cmdline("Go").unwrap();
        assert!(!s.lisp_running());
    }
}

#[test]
fn review_escape_cancels_nested_pan_and_move_but_keeps_lisp() {
    let (mut s, _, keyword_prompt) = review_session_at_held_move();
    s.start("'pan").unwrap();
    assert_eq!(s.running.as_ref().unwrap().id, "pan");
    s.cancel();
    assert!(s.running.is_none(), "Esc cancels the transparent command and MOVE");
    assert_eq!(s.prompt_text(), keyword_prompt);
    assert!(s.lisp_running());
    s.cmdline("Go").unwrap();
    assert!(!s.lisp_running());
}

#[test]
fn review_block_editor_discard_does_not_take_the_workspace_from_a_held_line() {
    use cadcraft_engine::EngineError;
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
    let handle = handles(&s)[0];
    s.execute("block", &json!({"name":"K","base":[0,0],"handles":[handle.hex()],"keep":"delete"})).unwrap();
    s.execute("line", &json!({"points": [[0, 4], [10, 4]]})).unwrap();
    let host = s.state().unwrap().doc.clone();
    s.execute("bedit", &json!({"name":"K"})).unwrap();
    let editor = s.state().unwrap().doc.clone();
    s.cmdline(r#"(progn (initget "Go") (getkword "Direction: ") (princ))"#).unwrap();
    let keyword_prompt = s.prompt_text();
    s.start("line").unwrap();
    s.cmdline("0,7").unwrap();
    let line_prompt = s.prompt_text();
    assert!(matches!(s.execute("bclose", &json!({"save":false})), Err(EngineError::Busy(_))));
    assert!(std::sync::Arc::ptr_eq(&editor, &s.state().unwrap().doc));
    assert_eq!(s.prompt_text(), line_prompt);
    s.cmdline("10,7 ").unwrap();
    assert_eq!(s.prompt_text(), keyword_prompt);
    s.cmdline("Go").unwrap();
    s.execute("bclose", &json!({"save":false})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&host, &s.state().unwrap().doc), "discard restores the host drawing");
}

#[test]
fn review_block_editor_discard_does_not_take_the_workspace_from_a_line_answered_by_lisp() {
    use cadcraft_engine::EngineError;
    let mut s = Session::new();
    s.lisp_by_frames(true);
    s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
    let handle = handles(&s)[0];
    s.execute("block", &json!({"name":"K","base":[0,0],"handles":[handle.hex()],"keep":"delete"})).unwrap();
    s.execute("line", &json!({"points": [[0, 4], [10, 4]]})).unwrap();
    let host = s.state().unwrap().doc.clone();
    s.execute("bedit", &json!({"name":"K"})).unwrap();
    let editor = s.state().unwrap().doc.clone();
    s.start("line").unwrap();
    s.cmdline(r#"(progn (setq i 0) (while (< i 600000) (setq i (1+ i))) '(0 7))"#).unwrap();
    assert!(s.lisp_answers_prompt(), "the routine's value answers LINE's point prompt");
    let line_prompt = s.prompt_text();
    let history = host_undo_len(&s);
    assert!(matches!(s.execute("bclose", &json!({"save":false})), Err(EngineError::Busy(_))));
    assert!(std::sync::Arc::ptr_eq(&editor, &s.state().unwrap().doc), "the editor workspace is still active");
    assert_eq!(s.prompt_text(), line_prompt);
    assert_eq!(host_undo_len(&s), history, "the refused discard pushed no history");
    assert!(s.lisp_answers_prompt(), "the answer still answers LINE");
    // The answer and LINE finish: an ordinary discard then returns to the host drawing.
    s.lisp_settle_answer();
    s.cancel();
    assert!(s.running.is_none() && !s.lisp_running());
    s.execute("bclose", &json!({"save":false})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&host, &s.state().unwrap().doc), "discard restores the host drawing");
}

/// Opening the Block Editor swaps the workspace as BCLOSE does: under a LINE the routine paused
/// in, which holds a snapshot of the host drawing, BEDIT is refused and LINE keeps its prompt.
#[test]
fn opening_the_block_editor_does_not_take_the_workspace_from_a_paused_line() {
    use cadcraft_engine::EngineError;
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
    let handle = handles(&s)[0];
    s.execute("block", &json!({"name":"K","base":[0,0],"handles":[handle.hex()],"keep":"delete"})).unwrap();
    s.cmdline(r#"(progn (command "_.LINE" "0,7" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command(), "{}", s.prompt_text());
    let line_prompt = s.prompt_text();
    assert!(matches!(s.execute("bedit", &json!({"name":"K"})), Err(EngineError::Busy(_))));
    assert_eq!(s.state().unwrap().block_editor(), None, "the Block Editor did not open");
    assert_eq!(s.prompt_text(), line_prompt, "LINE keeps its prompt");
    // With LINE and the routine ended, BEDIT opens as usual.
    s.cancel();
    assert!(s.running.is_none() && !s.lisp_running());
    s.execute("bedit", &json!({"name":"K"})).unwrap();
    assert_eq!(s.state().unwrap().block_editor(), Some("K"));
}

#[test]
fn review_paused_line_takes_its_underscore_undo_keyword() {
    let mut s = Session::new();
    s.cmdline(r#"(progn (command "_.LINE" "0,0" "10,0" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command());
    let previous = handles(&s);
    assert_eq!(previous.len(), 1);
    s.cmdline("_U").unwrap();
    assert!(handles(&s).is_empty(), "LINE took back its own segment");
    assert_eq!(s.running.as_ref().unwrap().id, "line");
}

#[test]
fn review_paused_selection_takes_last_and_crossing_inputs() {
    for input in ["L  0,0 0,3", "_C -1,0 11,2  0,0 0,3", "F -1,0 11,2   0,0 0,3"] {
        let mut s = Session::new();
        s.execute("line", &json!({"points": [[0, 1], [10, 1]]})).unwrap();
        let handle = handles(&s)[0];
        s.cmdline(r#"(progn (command "_.MOVE" pause) (princ))"#).unwrap();
        assert!(s.lisp_paused_in_command(), "{}", s.prompt_text());
        s.cmdline(input).unwrap();
        assert!((line_y(&s, handle) - 4.0).abs() < 1e-9, "{input}: {}", s.prompt_text());
    }
}
