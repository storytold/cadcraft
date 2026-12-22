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

/// A session with one circle where CIRCLE at 0,0 was given the expression `value` as its radius:
/// with frames the expression is still being worked out, without them it has answered.
fn circle_given(frames: bool, value: &str) -> Session {
    let mut s = session_with_a_circle(frames);
    s.cmdline("circle 0,0").unwrap();
    s.cmdline(&slow(value)).unwrap();
    assert_eq!(s.lisp_busy(), frames, "only frames leave the expression waiting");
    s
}

/// A session with one circle where LINE, one segment drawn, was given the expression `value` as
/// its next point: with frames the expression is still being worked out.
fn line_given(frames: bool, value: &str) -> Session {
    let mut s = session_with_a_circle(frames);
    s.cmdline("line 0,0 5,5").unwrap();
    s.cmdline(&slow(value)).unwrap();
    assert_eq!(s.lisp_busy(), frames, "only frames leave the expression waiting");
    s
}

/// The name of the command that waits for input.
fn running(s: &Session) -> Option<&str> {
    s.running.as_ref().map(|r| r.id.as_str())
}

/// A table pasted from the clipboard starts its command after the value the frames are working
/// out has answered its prompt, as a command typed meanwhile does: a value that ends the waiting
/// command ends it, and one that leaves it running is in the drawing before that command is
/// cancelled for the paste.
#[test]
fn a_pasted_table_comes_after_a_pending_expressions_value() {
    for frames in [false, true] {
        let mut s = circle_given(frames, "5");
        s.start_paste_table("a\tb\n1\t2", None).unwrap();
        assert_eq!(radii(&s), [1.0, 5.0], "frames {frames}: the radius ended CIRCLE first");
        assert_eq!(running(&s), Some("pastetable"), "frames {frames}");

        let mut s = line_given(frames, "(list 9 9)");
        s.start_paste_table("a\tb\n1\t2", None).unwrap();
        assert_eq!(running(&s), Some("pastetable"), "frames {frames}");
        assert!(!s.lisp_running(), "frames {frames}: nothing of the expression is left");
        let (a, b, c) = (Vec2::new(0.0, 0.0), Vec2::new(5.0, 5.0), Vec2::new(9.0, 9.0));
        assert_eq!(lines(&s), [(a, b), (b, c)], "frames {frames}: the point was LINE's before the paste cancelled it");
        s.cancel();
        s.undo().unwrap();
        assert!(lines(&s).is_empty(), "frames {frames}: both segments are LINE's one undo step");
        assert_eq!(radii(&s), [1.0], "frames {frames}: and nothing before them");
    }
}

/// An expression that fails while a pasted table waits behind it ends its command as it does
/// without frames, and the paste starts.
#[test]
fn a_pasted_table_comes_after_a_pending_expression_that_fails() {
    for frames in [false, true] {
        let mut s = line_given(frames, "(car 1)");
        s.start_paste_table("a\tb\n1\t2", None).unwrap();
        assert_eq!(running(&s), Some("pastetable"), "frames {frames}");
        assert!(!s.lisp_running(), "frames {frames}");
        assert!(s.log.iter().any(|l| l.starts_with("; error: bad argument")), "frames {frames}: the failure is reported as it is: {:?}", s.log);
        assert_eq!(lines(&s).len(), 1, "frames {frames}");
    }
}

/// A click on a grip starts its edit after the pending value has answered its prompt.
#[test]
fn a_grip_edit_comes_after_a_pending_expressions_value() {
    for frames in [false, true] {
        let mut s = circle_given(frames, "5");
        let first = s.doc().unwrap().model.iter().next().unwrap().handle;
        s.start_grip_edit(&[(first, 0)]).unwrap();
        assert_eq!(radii(&s), [1.0, 5.0], "frames {frames}: the radius ended CIRCLE first");
        assert_eq!(running(&s), Some("grip"), "frames {frames}");
    }
}

/// A programmatic undo or redo ends the running command first, and the command a pending value
/// ends has ended with that value: U takes back that command, not the step before it, and REDO
/// finds what it finds without frames.
#[test]
fn a_programmatic_undo_comes_after_a_pending_expressions_value() {
    for frames in [false, true] {
        let mut s = circle_given(frames, "5");
        s.execute("u", &serde_json::json!({})).unwrap();
        assert_eq!(radii(&s), [1.0], "frames {frames}: U took back the CIRCLE the value ended");
        assert!(!s.lisp_running() && s.running.is_none(), "frames {frames}");
    }
    let redone = [false, true].map(|frames| {
        let mut s = session_with_a_circle(frames);
        s.cmdline("circle 0,0 2").unwrap();
        s.execute("u", &serde_json::json!({})).unwrap();
        s.cmdline("circle 0,0").unwrap();
        s.cmdline(&slow("5")).unwrap();
        s.execute("redo", &serde_json::json!({})).unwrap();
        radii(&s)
    });
    assert_eq!(redone[1], redone[0], "REDO after a value worked out over frames, and at once");
    assert!(redone[0].contains(&5.0), "{redone:?}");
}

/// An object picked from the selection-cycling list while the frames work out the value that
/// ends the command is picked with no command running, as it is without frames: it is selected.
#[test]
fn a_cycled_pick_comes_after_a_pending_expressions_value() {
    for frames in [false, true] {
        let mut s = circle_given(frames, "5");
        let first = s.doc().unwrap().model.iter().next().unwrap().handle;
        s.pick_cycled(first, false).unwrap();
        assert_eq!(radii(&s), [1.0, 5.0], "frames {frames}");
        assert_eq!(s.selection(), [first], "frames {frames}: the pick selected the object");
    }
}

/// A line typed while the frames work out the value before a free-text prompt is that prompt's
/// text, spaces included, as it is when the value was worked out at once.
#[test]
fn a_line_typed_during_the_expression_is_the_text_of_the_prompt_after_it() {
    for frames in [false, true] {
        let mut s = session(frames);
        s.cmdline("text 0,0 2.5").unwrap();
        s.cmdline(&slow("0")).unwrap();
        assert_eq!(s.lisp_busy(), frames);
        s.cmdline("two words").unwrap();
        s.cmdline("").unwrap();
        let texts: Vec<String> =
            s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.value.clone()) } else { None }).collect();
        assert_eq!(texts, ["two words"], "frames {frames}: {}", s.prompt_text());
    }
}

/// Reading the drawing through `execute`, as panels do while they are open, is no input: the
/// expression goes on waiting for its frames, and Esc still stops it.
#[test]
fn a_read_through_execute_leaves_the_expression_to_its_frames() {
    let mut s = session_with_a_circle(true);
    s.cmdline("circle 0,0").unwrap();
    s.cmdline(&format!("(progn {ENDLESS} 5)")).unwrap();
    s.execute("drawing.inspect", &serde_json::json!({})).unwrap();
    assert!(s.lisp_busy(), "the read did not run the expression to its allowance");
    assert_eq!(stopped_by_allowance(&s), None);
    s.cancel();
    assert!(!s.lisp_running() && s.running.is_none());
    assert_eq!(radii(&s), [1.0]);
}

/// The centres of the drawing's circles.
fn centres(s: &Session) -> Vec<Vec2> {
    let circle = |k: &EntityKind| if let EntityKind::Circle(c) = k { Some(c.center.xy()) } else { None };
    s.doc().unwrap().model.iter().filter_map(|e| circle(&e.kind)).collect()
}

/// A press-and-drag selection window started while the frames work out a point for ERASE's
/// "Select objects" comes after that point, as it does without frames: the drag's two corners
/// make the window, so the circle inside it is erased and the one between the expression's
/// point and the drag's first corner stays.
#[test]
fn a_dragged_window_comes_after_a_pending_expressions_point() {
    let (kept, inside) = (Vec2::new(5.0, 5.0), Vec2::new(15.0, 15.0));
    for frames in [false, true] {
        let mut s = session(frames);
        s.settings.pickdrag = true;
        s.cmdline("circle 5,5 1").unwrap();
        s.cmdline("circle 15,15 1").unwrap();
        s.cmdline("erase").unwrap();
        s.cmdline(&slow("(list 0 0)")).unwrap();
        assert_eq!(s.lisp_busy(), frames, "only frames leave the expression waiting");
        assert!(s.begin_window(Vec2::new(10.0, 10.0)), "frames {frames}: the drag opened a window");
        assert!(!s.lisp_running(), "frames {frames}: nothing of the expression is left");
        s.input(Input::Point(Vec2::new(20.0, 20.0))).unwrap();
        assert!(s.pending_window.is_none(), "frames {frames}: the drag's end closed its window");
        s.input(Input::Enter).unwrap();
        assert!(s.running.is_none(), "frames {frames}: {}", s.prompt_text());
        assert_eq!(centres(&s), [kept], "frames {frames}: only the circle at {inside:?} was in the window");
    }
}

/// A deferred LISP point answer with Shift held still uses add mode, matching synchronous evaluation,
/// and leaves `shift_down` intact between frames and after delivery.
#[test]
fn deferred_lisp_point_answer_ignores_held_shift() {
    for frames in [false, true] {
        let mut s = session(frames);
        s.cmdline("line 0,0 10,0 ").unwrap();
        let h = s.doc().unwrap().model.handles()[0];
        s.start("move").unwrap();
        s.input(Input::Point(Vec2::new(5.0, 0.0))).unwrap();
        assert_eq!(s.selection(), vec![h]);
        s.shift_down = true;
        s.cmdline(&slow("(list 5 0)")).unwrap();
        assert!(s.shift_down, "frames {frames}: Shift stays intact between frames");
        if frames {
            frames_to_the_end(&mut s);
        }
        assert!(s.shift_down, "frames {frames}: Shift restored after answer delivery");
        assert_eq!(s.selection(), vec![h], "frames {frames}: deferred LISP point must not remove");
    }
}
