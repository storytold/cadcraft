//! Transparent commands with their own prompts run nested inside the active command.

use cadcraft_engine::Session;

fn lines(s: &Session) -> usize {
    s.doc().map(|d| d.entity_count()).unwrap_or(0)
}

#[test]
fn transparent_zoom_resumes_the_running_command() {
    let mut s = Session::new();
    s.cmdline("LINE 0,0").unwrap();
    s.cmdline("'ZOOM").unwrap();
    // The nested command prompts; the outer one is suspended, not cancelled.
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("zoom"));
    assert!(s.prompt_text().starts_with(">>"), "{}", s.prompt_text());
    assert!(!s.log.iter().any(|l| l.contains("*Cancel*")), "{:?}", s.log);
    s.cmdline("W").unwrap();
    s.cmdline("-5,-5").unwrap();
    s.cmdline("15,15").unwrap();
    // ZOOM ended: LINE prompts again for the next point.
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("line"), "{}", s.prompt_text());
    assert!(!s.prompt_text().starts_with(">>"));
    s.cmdline("10,0").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(lines(&s), 1);
    // Enter repeats the outer command, not the transparent one.
    assert_eq!(s.last_command.as_deref(), Some("line"));
    s.cmdline("").unwrap();
    s.cancel();
    // Scripts nest the same way.
    s.script("LINE 0,0 '-PAN 0,0 1,1 5,0\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), 2);
    // Enter ends the nested command; Esc and a new command cancel both levels.
    s.cmdline("CIRCLE 0,0").unwrap();
    s.cmdline("'PAN").unwrap();
    s.cmdline("").unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("circle"));
    s.cmdline("'ZOOM").unwrap();
    s.cancel();
    assert!(s.running.is_none() && s.suspended.is_none());
    s.cmdline("CIRCLE 0,0").unwrap();
    s.cmdline("'ZOOM").unwrap();
    s.start("LINE").unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("line"));
    assert!(s.suspended.is_none());
}

/// #3273 review: GETVAR typed transparently inside LINE reads the command state LINE is in, and
/// LINE then carries on.
#[test]
fn transparent_getvar_sees_the_command_it_runs_inside() {
    let mut s = Session::new();
    s.cmdline("LINE 0,0").unwrap();
    s.cmdline("'GETVAR CMDNAMES").unwrap();
    // The value, then LINE resuming.
    let tail = |s: &Session| s.log[s.log.len().saturating_sub(2)..].to_vec();
    assert_eq!(tail(&s), ["CMDNAMES = LINE", "Resuming LINE command."]);
    s.cmdline("'GETVAR CMDACTIVE").unwrap();
    assert_eq!(tail(&s), ["CMDACTIVE = 3", "Resuming LINE command."], "a command, and a transparent one in it");
    // A transparent command still prompting is named after the one it runs inside.
    s.cmdline("'PAN").unwrap();
    assert_eq!(cadcraft_engine::sysvars::get(&s, "CMDNAMES"), Some(serde_json::json!("LINE'PAN")));
    s.cmdline("").unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("line"), "{}", s.prompt_text());
    s.cmdline("10,0").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(lines(&s), 1);
    assert_eq!(cadcraft_engine::sysvars::get(&s, "CMDACTIVE"), Some(serde_json::json!(0)));
}

/// `'CAL` typed at a prompt answers it with the value, in full and not as the rounded text shown.
#[test]
fn transparent_cal_answers_the_prompt_it_was_typed_at() {
    use cadcraft_engine::doc::EntityKind;
    let mut s = Session::new();
    // A point, then a number.
    s.script("CIRCLE 'CAL\n[2,3]*2\n'CAL\n10/3\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let made = s.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Circle(c) = &e.kind { Some((c.center, c.radius)) } else { None });
    let (center, radius) = made.expect("a circle");
    assert_eq!((center.x, center.y), (4.0, 6.0));
    assert!((radius - 10.0 / 3.0).abs() < 1e-12, "{radius}");

    // With no value the command still waits, and a value CAL gave on its own answers nothing.
    s.script("CAL 7\n").unwrap();
    s.script("CIRCLE 0,0\n'CAL\n2+\n").unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("circle"));
    s.script("'CAL\n\n").unwrap();
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("circle"));
    assert_eq!(lines(&s), 1);
}

/// A whole number stays one after a sum that is off by a rounding error.
#[test]
fn transparent_cal_answers_a_prompt_for_a_whole_number() {
    let mut s = Session::new();
    s.script("POLYGON 'CAL\n0.1*3*10\n0,0 I 5\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), 1);
}

/// What was pending at the prompt (a point modifier, a selection window) is still so when the
/// command resumes, so a value from `'CAL` goes where it was meant to.
#[test]
fn a_transparent_command_keeps_what_was_pending_at_the_prompt() {
    use cadcraft_engine::{doc::EntityKind, geom::Vec2};
    let line_ends = |s: &Session| -> Vec<Vec2> {
        s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.xy()) } else { None }).collect()
    };
    for (script, end) in [
        ("LINE 0,0 FROM 'CAL\n[10,10]\n@5,0\n\n", (15.0, 10.0)),
        ("LINE 0,0 M2P 2,2 'CAL\n[10,10]\n\n", (6.0, 6.0)),
        ("LINE 0,0 .X 7,1 '-PAN 0,0 1,1 0,3\n\n", (7.0, 3.0)),
        ("LINE 0,0 FROM 10,10 'ZOOM W 1,1 2,2 @5,0\n\n", (15.0, 10.0)),
        ("LINE 0,0 M2P 10,10 NON 'ZOOM W 1,1 2,2 @4,0\n\n", (12.0, 10.0)),
        ("LINE 0,0 <90 'CAL\n5+5\n\n", (0.0, 10.0)),
    ] {
        let mut s = Session::new();
        s.cursor = Vec2::new(0.0, 50.0);
        s.script(script).unwrap();
        assert!(s.running.is_none(), "{script}: {}", s.prompt_text());
        let ends = line_ends(&s);
        assert!(matches!(ends.as_slice(), [e] if e.near(Vec2::new(end.0, end.1), 1e-9)), "{script}: {ends:?}");
    }

    // The value is the window's other corner, not a pick: only the line inside goes.
    let mut s = Session::new();
    s.script("LINE 0,0 10,0\n\nLINE 1,1 2,2\n\n").unwrap();
    s.script("ERASE W -1,-1 'CAL\n[5,0]+[0,3]\n\n").unwrap();
    assert_eq!(line_ends(&s), [Vec2::new(10.0, 0.0)]);

    // Esc in the transparent command ends both, and nothing pending is left for the next one.
    s.script("LINE 0,0 FROM 'CAL\n").unwrap();
    s.cancel();
    s.script("LINE 0,0 4,4\n\n").unwrap();
    assert_eq!(line_ends(&s), [Vec2::new(10.0, 0.0), Vec2::new(4.0, 4.0)]);
}

/// A value from `'CAL` is one answer to a routine's `pause`.
#[test]
fn transparent_cal_answers_one_pause() {
    let mut s = Session::new();
    s.cmdline("(command \"_.LINE\" \"0,0\" pause pause \"\")").unwrap();
    for t in ["'CAL", "[1,1]", "2,5"] {
        s.cmdline(t).unwrap();
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(lines(&s), 2);
}
