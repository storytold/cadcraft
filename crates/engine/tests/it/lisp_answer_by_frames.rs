//! An AutoLISP expression typed at a command's prompt, in a host that draws frames (#3666): it
//! runs a slice per frame, so Esc stops it, and nothing else about its answer changes.

use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, Session};

/// A loop that never ends within any allowance, counting in `i`.
const ENDLESS: &str = "(setq i 0) (while (< i 2000000000) (setq i (1+ i)))";

/// A session whose host draws frames, when `frames`.
fn session(frames: bool) -> Session {
    let mut s = Session::new();
    s.lisp_by_frames(frames);
    s
}

/// How far the loop counted.
fn counted(s: &Session) -> f64 {
    s.lisp_var("I").as_number().unwrap_or(0.0)
}

/// The radii of the drawing's circles.
fn radii(s: &Session) -> Vec<f64> {
    let circle = |k: &EntityKind| if let EntityKind::Circle(c) = k { Some(c.radius) } else { None };
    s.doc().unwrap().model.iter().filter_map(|e| circle(&e.kind)).collect()
}

/// The line that says the expression ran out of its allowance, if the log has one.
fn stopped_by_allowance(s: &Session) -> Option<&String> {
    s.log.iter().find(|l| l.starts_with("; error:") && l.contains("steps"))
}

/// Draw frames until the routine needs no more; how many it took.
fn frames_to_the_end(s: &mut Session) -> usize {
    let mut frames = 0;
    while s.lisp_busy() && frames < 10_000 {
        s.lisp_tick();
        frames += 1;
    }
    assert!(!s.lisp_busy(), "the routine ended");
    frames
}

/// How far [`ENDLESS`] counts as CIRCLE's radius before its allowance stops it, where no frame is
/// drawn.
fn counted_to_the_allowance() -> f64 {
    let mut s = session(false);
    s.cmdline(&format!("circle 0,0 (progn {ENDLESS} 5)")).unwrap();
    assert!(stopped_by_allowance(&s).is_some(), "{:?}", s.log);
    counted(&s)
}

/// Esc between two frames stops the expression well before its allowance does, and ends the
/// command it was typed in as a failed expression does. Without frames nothing can come between.
#[test]
fn esc_stops_an_expression_typed_at_a_prompt() {
    let mut s = session(true);
    s.cmdline("circle 0,0").unwrap();
    s.cmdline(&format!("(progn {ENDLESS} 5)")).unwrap();
    assert!(s.lisp_busy(), "the expression waits for the next frame: {:?}", s.log);
    assert!(s.running.is_some(), "CIRCLE still waits for its radius");
    s.lisp_tick();
    assert!(s.lisp_busy(), "one more frame did not end it");
    s.cancel();
    assert!(!s.lisp_running(), "Esc stopped the expression");
    assert!(s.running.is_none(), "and the command with it: {}", s.prompt_text());
    assert_eq!(stopped_by_allowance(&s), None, "Esc stopped it, not the allowance");
    assert!(counted(&s) < counted_to_the_allowance() / 2.0, "it stopped early");
    assert!(radii(&s).is_empty(), "the stopped expression gave no radius");
    // The command line takes the next command.
    s.cmdline("circle 0,0 2").unwrap();
    assert_eq!(radii(&s), [2.0]);
}

/// A value that takes several frames answers the prompt it was typed at, as one worked out at
/// once does.
#[test]
fn a_value_worked_out_over_frames_answers_the_prompt() {
    let rounds = (counted_to_the_allowance() / 4.0) as i64;
    let expr = format!("(progn (setq i 0) (while (< i {rounds}) (setq i (1+ i))) 5)");
    let mut by_frames = session(true);
    by_frames.cmdline(&format!("circle 0,0 {expr}")).unwrap();
    assert!(radii(&by_frames).is_empty(), "no radius before the frames worked it out");
    assert!(frames_to_the_end(&mut by_frames) > 1);
    assert!(by_frames.running.is_none(), "the radius ended CIRCLE: {}", by_frames.prompt_text());
    let mut at_once = session(false);
    at_once.cmdline(&format!("circle 0,0 {expr}")).unwrap();
    assert_eq!(radii(&by_frames), radii(&at_once));
    assert_eq!(radii(&by_frames), [5.0]);
}

/// The allowance holds across frames too: an endless expression ends where it does without them,
/// with the same message, and takes its command with it.
#[test]
fn frames_do_not_lengthen_the_allowance() {
    let mut s = session(true);
    s.cmdline(&format!("circle 0,0 (progn {ENDLESS} 5)")).unwrap();
    assert!(frames_to_the_end(&mut s) > 1);
    let mut at_once = session(false);
    at_once.cmdline(&format!("circle 0,0 (progn {ENDLESS} 5)")).unwrap();
    assert!(stopped_by_allowance(&s).is_some(), "{:?}", s.log);
    assert_eq!(stopped_by_allowance(&s), stopped_by_allowance(&at_once));
    assert_eq!(counted(&s), counted(&at_once));
    assert!(s.running.is_none() && radii(&s).is_empty());
}

/// What is typed while the frames work out a value comes after that value, as it did when the
/// prompt took nothing until the expression ended: LINE's second point is the expression's and the
/// typed point is its third.
#[test]
fn an_input_during_the_expression_comes_after_its_value() {
    let rounds = (counted_to_the_allowance() / 4.0) as i64;
    let mut s = session(true);
    s.cmdline("line 0,0").unwrap();
    s.cmdline(&format!("(progn (setq i 0) (while (< i {rounds}) (setq i (1+ i))) (list 5 5))")).unwrap();
    assert!(s.lisp_busy(), "the expression waits for the next frame");
    s.cmdline("10,0").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let ends: Vec<(Vec2, Vec2)> =
        s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a.xy(), l.b.xy())) } else { None }).collect();
    assert_eq!(ends, [(Vec2::new(0.0, 0.0), Vec2::new(5.0, 5.0)), (Vec2::new(5.0, 5.0), Vec2::new(10.0, 0.0))]);
}

/// A script's line is answered before its next line is read, in a host with frames too: nothing
/// would draw a frame inside the script.
#[test]
fn a_script_gets_the_value_before_its_next_line() {
    let rounds = (counted_to_the_allowance() / 4.0) as i64;
    let mut s = session(true);
    s.script(&format!("circle 0,0 (progn (setq i 0) (while (< i {rounds}) (setq i (1+ i))) 5)\ncircle 0,0 2\n")).unwrap();
    assert_eq!(radii(&s), [5.0, 2.0]);
}

/// An expression that takes several frames to work out `value`.
pub(super) fn slow(value: &str) -> String {
    let rounds = (counted_to_the_allowance() / 4.0) as i64;
    format!("(progn (setq i 0) (while (< i {rounds}) (setq i (1+ i))) {value})")
}

/// The ends of the drawing's lines, in draw order.
fn lines(s: &Session) -> Vec<(Vec2, Vec2)> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some((l.a.xy(), l.b.xy())) } else { None }).collect()
}

/// A session with one circle, its own undo step, drawn before anything else.
fn session_with_a_circle(frames: bool) -> Session {
    let mut s = session(frames);
    s.cmdline("circle 50,50 1").unwrap();
    s
}

/// The value of a routine that ended in an earlier frame is not the answer of an expression the
/// frames are still working out: the prompt gets that expression's own value, once.
#[test]
fn a_deferred_answer_is_not_an_earlier_routines_value() {
    let mut s = session(true);
    s.cmdline(&slow("(list 99 99)")).unwrap();
    assert!(frames_to_the_end(&mut s) > 1, "the routine at Command: ended in a later frame");
    s.cmdline("line 0,0").unwrap();
    s.cmdline(&slow("(list 5 5)")).unwrap();
    assert!(s.lisp_busy(), "the expression waits for the next frame: {:?}", lines(&s));
    assert!(lines(&s).is_empty(), "nothing has answered the prompt yet");
    frames_to_the_end(&mut s);
    s.cmdline("").unwrap();
    assert_eq!(lines(&s), [(Vec2::new(0.0, 0.0), Vec2::new(5.0, 5.0))]);
}

/// A routine that goes on in later frames has no value yet: the call that started it returns
/// none, whatever an earlier routine left.
#[test]
fn a_routine_that_goes_on_returns_no_earlier_value() {
    let mut s = session(true);
    s.cmdline(&slow("(list 99 99)")).unwrap();
    frames_to_the_end(&mut s);
    let started = s.lisp_eval(&slow("7"), false, false, Vec::new()).unwrap();
    assert!(s.lisp_busy(), "the routine waits for the next frame");
    assert!(started.is_none(), "{started:?}");
}

/// Esc in an expression the frames are working out ends its command as Esc at the prompt does:
/// what the command drew stays, as one undo step of its own.
#[test]
fn esc_in_an_expression_keeps_the_commands_undo_step() {
    let mut s = session_with_a_circle(true);
    s.cmdline("line 0,0 5,5").unwrap();
    s.cmdline(&format!("(progn {ENDLESS} (list 9 9))")).unwrap();
    assert!(s.lisp_busy(), "the expression waits for the next frame");
    s.cancel();
    assert!(s.running.is_none() && !s.lisp_running(), "{}", s.prompt_text());
    let mut plain = session_with_a_circle(true);
    plain.cmdline("line 0,0 5,5").unwrap();
    plain.cancel();
    assert_eq!(lines(&s), lines(&plain), "Esc keeps the segment");
    for step in ["the segment", "the circle"] {
        assert_eq!(s.undo().unwrap(), plain.undo().unwrap(), "U takes back {step}");
        assert_eq!((lines(&s), radii(&s)), (lines(&plain), radii(&plain)), "U takes back {step}");
    }
    assert!(lines(&s).is_empty() && radii(&s).is_empty());
}

/// The same when the expression was typed at the prompt of a transparent command inside LINE:
/// Esc ends both, and LINE's segment is still LINE's undo step.
#[test]
fn esc_in_an_expression_at_a_transparent_prompt_keeps_the_outer_commands_undo_step() {
    let mut s = session_with_a_circle(true);
    s.cmdline("line 0,0 5,5").unwrap();
    s.cmdline("'zoom").unwrap();
    assert!(s.suspended.is_some(), "ZOOM runs inside LINE: {}", s.prompt_text());
    s.cmdline(&format!("(progn {ENDLESS} 2)")).unwrap();
    assert!(s.lisp_busy(), "the expression waits for the next frame: {}", s.prompt_text());
    s.cancel();
    assert!(s.running.is_none() && s.suspended.is_none() && !s.lisp_running(), "{}", s.prompt_text());
    assert_eq!(lines(&s).len(), 1, "Esc keeps the segment");
    s.undo().unwrap();
    assert!(lines(&s).is_empty(), "U takes the segment back");
    assert_eq!(radii(&s), [1.0], "and nothing before it");
}

/// An expression that fails ends its command, with frames (found out when the next input waits
/// for it) and without: what the command drew is still its own undo step.
#[test]
fn a_failed_expression_keeps_the_commands_undo_step() {
    for frames in [false, true] {
        let mut s = session_with_a_circle(frames);
        s.cmdline("line 0,0 5,5").unwrap();
        s.cmdline(&slow("(car 1)")).unwrap();
        assert_eq!(s.lisp_busy(), frames);
        if frames {
            s.input(Input::Point(Vec2::new(9.0, 9.0))).unwrap();
        }
        assert!(s.running.is_none() && !s.lisp_running(), "frames {frames}: the failed expression ended LINE: {}", s.prompt_text());
        assert_eq!(lines(&s).len(), 1, "frames {frames}: the segment stays");
        s.undo().unwrap();
        assert!(lines(&s).is_empty(), "frames {frames}: U takes the segment back");
        assert_eq!(radii(&s), [1.0], "frames {frames}: and nothing before it");
    }
}

/// A value the frames worked out leaves the command one undo step, as a value worked out at once
/// does: U takes back every segment of the LINE.
#[test]
fn a_command_answered_over_frames_is_one_undo_step() {
    for frames in [false, true] {
        let mut s = session_with_a_circle(frames);
        s.cmdline("line 0,0 5,5").unwrap();
        s.cmdline(&slow("(list 9 9)")).unwrap();
        if frames {
            assert!(frames_to_the_end(&mut s) > 1);
        }
        s.cmdline("").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        assert_eq!(lines(&s).len(), 2, "frames {frames}");
        s.undo().unwrap();
        assert!(lines(&s).is_empty(), "frames {frames}: one U takes back both segments");
        assert_eq!(radii(&s), [1.0], "frames {frames}: and nothing before them");
    }
}
