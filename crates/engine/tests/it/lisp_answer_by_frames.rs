//! An AutoLISP expression typed at a command's prompt, in a host that draws frames (#3666): it
//! runs a slice per frame, so Esc stops it, and nothing else about its answer changes.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2;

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
