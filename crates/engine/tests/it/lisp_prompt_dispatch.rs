//! What a command line may give a routine's waiting `get…` prompt, and what stays a drawing
//! command: direct distance entry at a point prompt, and a command named with the Greek keyboard
//! layout.
//!
//! The alias store is process-wide: each test holds the binary's one alias lock (see
//! `alias_lock`) while it changes the aliases, and clears them in a drop guard.

use cadcraft_engine::Session;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::snap::tracking::{Acquired, CursorQuery};
use serde_json::json;

use crate::alias_lock::alias_lock;

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// The aliases these tests set, cleared even when an assertion fails.
struct ClearAliases;

impl Drop for ClearAliases {
    fn drop(&mut self) {
        let mut s = Session::new();
        let _ = s.execute("aliasedit", &json!({ "clear": true }));
    }
}

/// `4242` and `7` name LINE as user aliases: both are also numbers a point prompt may read as a
/// direct distance.
fn aliased_line(s: &mut Session) {
    s.execute("aliasedit", &json!({ "clear": true })).unwrap();
    s.execute("aliasedit", &json!({ "set": { "4242": "line", "7": "line" } })).unwrap();
    assert_eq!(cadcraft_engine::cmd::resolve_alias("4242"), "line");
    assert_eq!(cadcraft_engine::cmd::resolve_alias("7"), "line");
}

fn saw(s: &Session, text: &str) -> bool {
    s.log.iter().any(|l| l.contains(text))
}

#[test]
fn a_distance_that_is_a_command_alias_answers_a_point_prompt_with_a_base() {
    let _one = alias_lock();
    let _clear = ClearAliases;
    let mut s = Session::new();
    aliased_line(&mut s);
    // The rubber band runs out along +X from the base.
    s.cursor = v(0.0, 0.0);
    s.cmdline(r#"(progn (setq p (getpoint '(0 0))) (princ p))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine waits at its getpoint: {:?}", s.prompt_text());
    let (inputs, started, origin) = (s.inputs, s.commands_started, s.command_origin());
    s.cmdline("4242").unwrap();
    assert!(!s.lisp_running(), "the distance answered the point prompt: {:?}", s.log);
    assert!(saw(&s, "(4242.0 0.0 0.0)"), "the routine got the point the distance names: {:?}", s.log);
    assert_eq!(s.inputs, inputs + 1, "one typed answer");
    assert_eq!(s.commands_started, started, "no command started");
    assert_eq!(s.command_origin(), origin, "an answer records no command origin");
}

#[test]
fn a_distance_that_is_a_command_alias_answers_a_tracking_point_prompt_without_a_base() {
    let _one = alias_lock();
    let _clear = ClearAliases;
    let mut s = Session::new();
    aliased_line(&mut s);
    s.cmdline(r#"(progn (setq p (getpoint)) (princ p))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine waits at its getpoint: {:?}", s.prompt_text());
    // An acquired point sends the path the cursor slides on; there is no prompt base point.
    s.tracking.toggle(Acquired::Temporary { at: v(5.0, 5.0) });
    let q = CursorQuery { base: None, deferred: false, corner: false, aperture: 0.5, tol: 0.1, now: 100.0, shift: false };
    let hit = s.snap_cursor(v(8.0, 5.04), &q);
    s.cursor = hit.point;
    let track = s.tracking.last.as_ref().expect("the cursor is on the tracking path");
    assert!(track.along().is_some(), "the path is one straight line from the acquired point: {track:?}");
    let (inputs, started, origin) = (s.inputs, s.commands_started, s.command_origin());
    s.cmdline("7").unwrap();
    assert!(!s.lisp_running(), "the distance answered the point prompt: {:?}", s.log);
    assert!(saw(&s, "(12.0 5.0 0.0)"), "the point is the distance along the tracking path: {:?}", s.log);
    assert_eq!(s.inputs, inputs + 1, "one typed answer");
    assert_eq!(s.commands_started, started, "no command started");
    assert_eq!(s.command_origin(), origin, "an answer records no command origin");
}

#[test]
fn a_command_alias_that_is_no_distance_is_still_busy_and_changes_nothing() {
    let _one = alias_lock();
    let _clear = ClearAliases;
    let mut s = Session::new();
    aliased_line(&mut s);
    s.cmdline(r#"(getpoint "Point: ")"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine waits at its getpoint: {:?}", s.prompt_text());
    let (inputs, started, origin) = (s.inputs, s.commands_started, s.command_origin());
    let refused = s.cmdline("4242").unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!(s.inputs, inputs, "the refused line answered nothing");
    assert_eq!(s.commands_started, started, "the refused line started nothing");
    assert_eq!(s.command_origin(), origin, "the refused line recorded no origin");
    assert!(s.lisp_running(), "the routine still waits for its point");
    assert!(s.prompt_text().contains("Point"), "the prompt is still the routine's: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.handles().len(), 0, "nothing was drawn or taken");
    s.cancel();
}

/// A routine whose LINE waits for its next point, and its `getpoint` with INITGET keywords: a
/// line naming LINE with the Greek keyboard layout is the drawing command, not the point.
#[test]
fn a_greek_command_name_does_not_answer_a_routines_point_prompt() {
    let _one = alias_lock();
    let mut s = Session::new();
    s.cmdline(r#"(progn (command "_.LINE" "0,0") (initget "Close") (getpoint) (princ))"#).unwrap();
    assert!(s.running.is_some() && s.lisp_running() && !s.lisp_busy(), "LINE and the getpoint both wait: {:?}", s.prompt_text());
    let prompt = s.prompt_text();
    for typed in ["ΛΙΝΕ 0,30 10,30 ", "_.ΛΙΝΕ 0,30 10,30 "] {
        let (inputs, started, origin) = (s.inputs, s.commands_started, s.command_origin());
        let refused = s.cmdline(typed).unwrap_err();
        assert!(refused.to_string().contains("busy"), "{typed}: {refused}");
        assert_eq!(s.inputs, inputs, "{typed}: the refused line answered nothing");
        assert_eq!(s.commands_started, started, "{typed}: the refused line started nothing");
        assert_eq!(s.command_origin(), origin, "{typed}: the refused line recorded no origin");
        assert!(s.lisp_running(), "{typed}: the routine still waits for its point");
        assert_eq!(s.prompt_text(), prompt, "{typed}: the getpoint prompt is untouched");
        assert_eq!(s.doc().unwrap().model.handles().len(), 0, "{typed}: LINE drew no segment");
    }
    // The routine's own keyword still answers it; LINE stays where it was.
    s.cmdline("Close").unwrap();
    assert!(!s.lisp_running(), "the keyword finished the routine: {:?}", s.log);
    assert!(s.running.is_some(), "LINE still waits for its next point");
    assert_eq!(s.doc().unwrap().model.handles().len(), 0, "neither line drew a segment");
    s.cancel();
}

/// A coordinate answers only a prompt that takes a point, as the command line reads one
/// (`typed_token`): an alias spelled `0,0` names LINE at a `getint` prompt too, so the line
/// naming it gives the routine nothing, and the next token is not its integer.
#[test]
fn a_coordinate_shaped_alias_does_not_answer_an_integer_prompt() {
    let _one = alias_lock();
    let _clear = ClearAliases;
    let mut s = Session::new();
    s.execute("aliasedit", &json!({ "clear": true })).unwrap();
    s.execute("aliasedit", &json!({ "set": { "0,0": "line" } })).unwrap();
    assert_eq!(cadcraft_engine::cmd::resolve_alias("0,0"), "line");
    s.cmdline(r#"(progn (setq n (getint "N: ")) (princ (* n 2)))"#).unwrap();
    assert!(s.lisp_running() && !s.lisp_busy(), "the routine waits for its integer: {:?}", s.prompt_text());
    let (inputs, started) = (s.inputs, s.commands_started);
    let refused = s.cmdline("0,0 7").unwrap_err();
    assert!(refused.to_string().contains("busy"), "{refused}");
    assert_eq!((s.inputs, s.commands_started), (inputs, started), "the refused line answered and started nothing");
    assert!(s.lisp_running(), "the routine still waits for its integer");
    assert!(s.prompt_text().contains("N:"), "the prompt is still the routine's: {}", s.prompt_text());
    assert_eq!(s.doc().unwrap().model.handles().len(), 0, "LINE drew no segment");
    // The prompt still takes the integer it asked for.
    s.cmdline("7").unwrap();
    assert!(!s.lisp_running(), "the integer answered the prompt: {:?}", s.log);
    assert!(s.log.iter().any(|l| l.contains("14")), "the routine read 7 as its integer: {:?}", s.log);
}

/// A bare system variable name starts SETVAR on it: at a command a routine paused in,
/// `FILLETRAD 2` is refused as `SETVAR FILLETRAD 2` is, not typed into the command's point prompt.
#[test]
fn a_system_variable_line_does_not_answer_a_paused_command() {
    let mut s = Session::new();
    s.cmdline(r#"(progn (command "_.LINE" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command(), "{}", s.prompt_text());
    let (prompt, inputs) = (s.prompt_text(), s.inputs);
    for line in ["SETVAR FILLETRAD 2", "FILLETRAD 2"] {
        assert!(matches!(s.cmdline(line), Err(cadcraft_engine::EngineError::Busy(_))), "{line}: {:?}", s.log);
        assert_eq!((s.prompt_text(), s.inputs), (prompt.clone(), inputs), "{line}: the paused LINE took nothing");
    }
    assert!(s.doc().unwrap().model.is_empty(), "nothing was drawn");
}

#[test]
fn review_prompt_plain_selection_undo_takes_one_word() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 1], [10, 1]] })).unwrap();
    s.cmdline(r#"(progn (command "_.MOVE" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command());
    s.cmdline("L").unwrap();
    assert_eq!(s.state().unwrap().selection.len(), 1);
    s.cmdline("_U").unwrap();
    assert!(s.state().unwrap().selection.is_empty(), "the single word undoes the selection");
}

#[test]
fn review_prompt_fence_undo_rejects_arguments() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 1], [10, 1]] })).unwrap();
    s.cmdline(r#"(progn (command "_.MOVE" "_F" "-1,0" "11,2" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command());
    let prompt = s.current_prompt().unwrap();
    let before = s.inputs;
    assert!(prompt.keywords.contains(&"Undo".to_string()), "{}", prompt.display());
    let tip = prompt.base.unwrap();
    assert!(matches!(s.cmdline("UNDO 1"), Err(cadcraft_engine::EngineError::Busy(_))));
    assert_eq!((s.current_prompt().unwrap().base, s.inputs), (Some(tip), before));
    s.cmdline("UNDO").unwrap();
    let previous = s.current_prompt().unwrap().base.unwrap();
    assert!(previous.x < tip.x && previous.y < tip.y, "Undo returns to the first fence point");
}

#[test]
fn review_prompt_fractional_radius_takes_a_command_alias_as_a_number() {
    let _one = alias_lock();
    let _clear = ClearAliases;
    let mut s = Session::new();
    s.execute("aliasedit", &json!({ "set": { "3/4": "line" } })).unwrap();
    assert_eq!(cadcraft_engine::cmd::resolve_alias("3/4"), "line");
    s.cmdline(r#"(progn (command "_.CIRCLE" "0,0" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command(), "{}", s.prompt_text());
    s.cmdline("3/4").unwrap();
    assert!(!s.lisp_running());
    let entity = s.doc().unwrap().model.iter().next().unwrap();
    assert!(matches!(&entity.kind, cadcraft_engine::doc::EntityKind::Circle(c) if (c.radius - 0.75).abs() < 1e-9));
}

/// Point filters and snap overrides are answers to a point prompt, and a quoted transparent
/// command runs inside the paused command: they are not drawing commands refused for being
/// named like EXPLODE, ZOOM or PARAMETERS.
#[test]
fn review_prompt_paused_point_command_takes_modifiers_and_quoted_transparent_commands() {
    for (typed, prompt) in [(".X", ".X of"), (".Z", ".Z of"), ("PAR", "Parallel of")] {
        let mut s = Session::new();
        s.cmdline(r#"(progn (command "_.LINE" "0,0" pause) (princ))"#).unwrap();
        assert!(s.lisp_paused_in_command(), "{}: {:?}", s.prompt_text(), s.log);
        let before = s.inputs;
        s.cmdline(typed).unwrap_or_else(|e| panic!("{typed}: {e}"));
        assert!(s.prompt_text().contains(prompt), "{typed}: {}", s.prompt_text());
        assert_eq!(s.inputs, before, "{typed}: a modifier takes no point yet");
        assert!(s.lisp_paused_in_command(), "{typed}: the routine stays paused in LINE");
        s.cancel();
        assert!(!s.lisp_running());
    }
    let mut s = Session::new();
    s.cmdline(r#"(progn (command "_.LINE" "0,0" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command(), "{}: {:?}", s.prompt_text(), s.log);
    s.cmdline("'ZOOM").unwrap_or_else(|e| panic!("'ZOOM: {e}"));
    assert!(s.log.iter().any(|l| l.contains(">>ZOOM")), "quoted ZOOM ran transparently inside LINE: {:?}", s.log);
    assert!(s.running.is_some(), "a command is still running");
}

#[test]
fn review_prompt_block_editor_takes_an_existing_command_named_block() {
    let mut s = Session::new();
    s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap();
    let handle = s.doc().unwrap().model.iter().next().unwrap().handle;
    s.execute("block", &json!({ "name": "LINE", "base": [0, 0], "handles": [handle.hex()], "keep": "delete" })).unwrap();
    s.cmdline(r#"(progn (command "_.BEDIT" pause) (princ))"#).unwrap();
    assert!(s.lisp_paused_in_command(), "{}", s.prompt_text());
    assert!(matches!(s.cmdline("LINE 0,0"), Err(cadcraft_engine::EngineError::Busy(_))));
    s.cmdline("LINE").unwrap();
    assert_eq!(s.state().unwrap().block_editor(), Some("LINE"));
    assert!(!s.lisp_running());
}
