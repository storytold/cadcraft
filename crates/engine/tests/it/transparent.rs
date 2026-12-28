//! Transparent commands with their own prompts run nested inside the active command.

use cadcraft_engine::Session;

fn lines(s: &Session) -> usize {
    s.doc().map(|d| d.entity_count()).unwrap_or(0)
}

/// Where the lines of model space end, in the order they were drawn.
fn line_ends(s: &Session) -> Vec<cadcraft_engine::geom::Vec2> {
    use cadcraft_engine::doc::EntityKind;
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.xy()) } else { None }).collect()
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
    use cadcraft_engine::geom::Vec2;
    for (script, end) in [
        ("LINE 0,0 FROM 'CAL\n[10,10]\n@5,0\n\n", (15.0, 10.0)),
        ("LINE 0,0 M2P 2,2 'CAL\n[10,10]\n\n", (6.0, 6.0)),
        ("LINE 0,0 .X 7,1 '-PAN 0,0 1,1 0,3\n\n", (7.0, 3.0)),
        ("LINE 0,0 FROM 10,10 'ZOOM W 1,1 2,2 @5,0\n\n", (15.0, 10.0)),
        ("LINE 0,0 M2P 10,10 NON 'ZOOM W 1,1 2,2 @4,0\n\n", (12.0, 10.0)),
        ("LINE 0,0 <90 'CAL\n5+5\n\n", (0.0, 10.0)),
        // With nothing pending, `@` goes on from the command's own last point.
        ("LINE 10,0 'ZOOM W 100,100 200,200 @5,5\n\n", (15.0, 5.0)),
        ("LINE 10,0 '-PAN 100,100 101,101 @5,5\n\n", (15.0, 5.0)),
        // ID and DIST are asked for a point to go on from.
        ("LINE 0,0 'ID 20,20 @5,0\n\n", (25.0, 20.0)),
        ("LINE 0,0 'DIST 20,20 30,30 @5,0\n\n", (25.0, 20.0)),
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

    // `@` for that corner is measured from where it was before the points ZOOM was given.
    for window in ["W -1,-1", "-1,-1"] {
        let mut s = Session::new();
        s.script("LINE 20,20 30,20\n\nLINE 1,1 2,2\n\nLINE 0,0 4,0\n\n").unwrap();
        s.script(&format!("ERASE {window} 'ZOOM W 100,100 200,200 @1,4\n\n")).unwrap();
        assert_eq!(line_ends(&s), [Vec2::new(30.0, 20.0)], "{window}");
    }

    // Esc in the transparent command ends both, and nothing pending is left for the next one.
    s.script("LINE 0,0 FROM 'CAL\n").unwrap();
    s.cancel();
    s.script("LINE 0,0 4,4\n\n").unwrap();
    assert_eq!(line_ends(&s), [Vec2::new(10.0, 0.0), Vec2::new(4.0, 4.0)]);
}

/// The points given to a transparent command leave no trace in the one it runs inside: not in the
/// segment polar tracking measures from, nor, when Esc ends both, in what `@` is measured from.
#[test]
fn points_of_a_transparent_command_stay_its_own() {
    use cadcraft_engine::geom::Vec2;
    let mut s = Session::new();
    s.script("LINE 0,0 10,0\n").unwrap();
    let segment = s.last_segment;
    assert!(segment.is_some());
    s.script("'-PAN 100,100 101,105\n").unwrap();
    assert_eq!(s.last_segment, segment);

    s.script("'ZOOM W 100,100\n").unwrap();
    s.cancel();
    assert!(s.running.is_none() && s.suspended.is_none());
    assert_eq!(s.last_point, Vec2::new(10.0, 0.0));
}

/// `@` after a transparent command goes on from the height of the command's own last point too.
#[test]
fn a_transparent_command_keeps_the_height_of_the_last_point() {
    use cadcraft_engine::doc::EntityKind;
    let mut s = Session::new();
    s.script("LINE 10,0,7 'ZOOM W 100,100 200,200 @5,5\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let ends: Vec<_> = s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b) } else { None }).collect();
    assert!(matches!(ends.as_slice(), [e] if (e.x - 15.0).abs() < 1e-9 && (e.y - 5.0).abs() < 1e-9 && (e.z - 7.0).abs() < 1e-9), "{ends:?}");
}

/// A value from `'CAL` is one answer to a routine's `pause`, also when a point modifier takes it.
#[test]
fn transparent_cal_answers_one_pause() {
    for typed in [&["'CAL", "[1,1]", "2,5"][..], &["<90", "'CAL", "2+3", "2,5"]] {
        let mut s = Session::new();
        s.cmdline("(command \"_.LINE\" \"0,0\" pause pause \"\")").unwrap();
        for t in typed {
            s.cmdline(t).unwrap();
        }
        assert!(s.running.is_none(), "{typed:?}: {}", s.prompt_text());
        assert_eq!(lines(&s), 2, "{typed:?}");
    }
}

/// A routine's `pause` waits for the point the command is given, whatever modifiers make it: a distance along a
/// typed angle answers it, and what a modifier keeps (FROM's base, TT's tracking point, a snap that found
/// nothing) does not.
#[test]
fn a_point_made_with_modifiers_answers_one_pause() {
    use cadcraft_engine::geom::Vec2;
    for (typed, ends) in [
        (&["<90", "10", "3,4"][..], [Vec2::new(0.0, 10.0), Vec2::new(3.0, 4.0)]),
        (&["FROM", "<90", "10", "@5,0", "3,4"], [Vec2::new(5.0, 10.0), Vec2::new(3.0, 4.0)]),
        (&["TT", "<90", "10", "1,2", "3,4"], [Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)]),
        (&["FROM", "10,10", "@5,0", "3,4"], [Vec2::new(15.0, 10.0), Vec2::new(3.0, 4.0)]),
        (&["FROM", "", "1,2", "3,4"], [Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)]),
        (&["END", "20,20", "3,4"], [Vec2::new(20.0, 20.0), Vec2::new(3.0, 4.0)]),
        (&["END", "900,900", "1,2", "3,4"], [Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)]),
    ] {
        let mut s = Session::new();
        // A line for END to find.
        s.script("LINE 20,20 30,20\n\n").unwrap();
        s.cmdline("(command \"_.LINE\" \"0,0\" pause pause \"\")").unwrap();
        for t in typed {
            assert!(s.running.is_some(), "{typed:?}: the routine waits before {t}");
            s.cmdline(t).unwrap();
        }
        assert!(s.running.is_none(), "{typed:?}: {}", s.prompt_text());
        let drawn = line_ends(&s).split_off(1);
        assert!(drawn.len() == 2 && drawn.iter().zip(ends).all(|(a, b)| a.near(b, 1e-9)), "{typed:?}: {drawn:?}");
    }
}

/// A modifier the routine gives before its `pause` is what the pause waits for: the point it takes is the answer, also
/// when the user makes that point with a modifier of their own.
#[test]
fn a_pause_for_a_modifiers_own_point_ends_when_it_has_it() {
    use cadcraft_engine::geom::Vec2;
    for (given, typed, end) in [
        ("\"_from\" pause \"@5,0\"", &["10,10"][..], Vec2::new(15.0, 10.0)),
        ("\"_from\" pause \"@5,0\"", &["<90", "10"], Vec2::new(5.0, 10.0)),
        ("\"_from\" pause \"@5,0\"", &["M2P", "10,10", "20,10"], Vec2::new(20.0, 10.0)),
        ("\"_m2p\" pause pause", &["2,2", "10,10"], Vec2::new(6.0, 6.0)),
        ("\"_.x\" pause pause", &["7,1", "2,3"], Vec2::new(7.0, 3.0)),
        ("\"_tt\" pause pause", &["9,9", "1,2"], Vec2::new(1.0, 2.0)),
        ("\"<90\" pause", &["10"], Vec2::new(0.0, 10.0)),
        // The pause begins inside CAL, with FROM and M2P set aside.
        ("\"_from\" \"'_cal\" pause \"@5,0\"", &["[10,10]"], Vec2::new(15.0, 10.0)),
        ("\"_m2p\" \"'_cal\" pause pause", &["[2,2]", "10,10"], Vec2::new(6.0, 6.0)),
        // END finds nothing and is gone, so the pause is for the command's point.
        ("\"_end\" pause", &["900,900", "FROM", "10,10", "@5,0"], Vec2::new(15.0, 10.0)),
    ] {
        let mut s = Session::new();
        s.cmdline(&format!("(command \"_.LINE\" \"0,0\" {given} \"\")")).unwrap();
        for t in typed {
            assert!(s.running.is_some(), "{given} {typed:?}: the routine waits before {t}");
            s.cmdline(t).unwrap();
        }
        assert!(s.running.is_none(), "{given} {typed:?}: {}", s.prompt_text());
        let ends = line_ends(&s);
        assert!(matches!(ends.as_slice(), [e] if e.near(end, 1e-9)), "{given} {typed:?}: {ends:?}");
    }
}

/// A pause goes on waiting through an input that does not give its command the point: one the command refuses, and
/// one for a transparent command the user starts at the pause. A pause the routine makes inside such a command is for
/// that command, and the one after it for the command it ran inside.
#[test]
fn a_pause_waits_past_a_refused_input_and_a_transparent_command() {
    use cadcraft_engine::geom::Vec2;
    for (given, typed) in [
        ("pause", &["abc", "3,4"][..]),
        ("pause", &["'_zoom", "W", "-5,-5", "15,15", "3,4"]),
        ("pause", &["'_zoom", "<90", "10", "15,15", "3,4"]),
        ("pause", &["'_cal", "", "3,4"]),
        ("pause", &["'ORTHOMODE", "0", "3,4"]),
        ("\"'_zoom\" \"W\" pause pause pause", &["-5,-5", "15,15", "3,4"]),
    ] {
        let mut s = Session::new();
        s.cmdline(&format!("(command \"_.LINE\" \"0,0\" {given} \"\")")).unwrap();
        for t in typed {
            assert!(s.running.is_some(), "{given} {typed:?}: the routine waits before {t}");
            s.cmdline(t).unwrap();
        }
        assert!(s.running.is_none(), "{given} {typed:?}: {}", s.prompt_text());
        let ends = line_ends(&s);
        assert!(matches!(ends.as_slice(), [e] if e.near(Vec2::new(3.0, 4.0), 1e-9)), "{given} {typed:?}: {ends:?}");
    }
}

/// A distance typed at the "Next point" of a TK the routine gave makes the same tracking point as a typed point, and
/// answers the pause the same way: the routine's Enter then ends TK, and the user's ends LINE.
#[test]
fn a_distance_typed_at_tracking_answers_the_pause_like_a_point() {
    for second in ["3,3", "3"] {
        let mut s = Session::new();
        s.cmdline("(command \"_.LINE\" \"0,0\" \"_tk\" pause pause \"\")").unwrap();
        s.cmdline("5,5").unwrap();
        s.cmdline(second).unwrap();
        assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("line"), "{second}: {}", s.prompt_text());
        s.cmdline("").unwrap();
        assert!(s.running.is_none(), "{second}: {}", s.prompt_text());
        assert_eq!(lines(&s), 1, "{second}");
    }
}

/// A pause for a selection goes on waiting while the prompt keeps what it was given: a typed selection mode and a
/// window's first corner. The last corner gives the command its objects.
#[test]
fn a_pause_for_a_selection_waits_for_the_selection() {
    for typed in [&["0,0", "5,5"][..], &["W", "0,0", "5,5"]] {
        let mut s = Session::new();
        s.script("LINE 1,1 2,2\n\n").unwrap();
        s.cmdline("(command \"_.ERASE\" pause \"\")").unwrap();
        for (i, t) in typed.iter().enumerate() {
            assert!(s.running.is_some(), "{typed:?}: the routine waits before {t}");
            s.cmdline(t).unwrap();
            if i + 1 < typed.len() {
                assert_eq!(lines(&s), 1, "{typed:?}: nothing is erased after {t}");
            }
        }
        assert!(s.running.is_none(), "{typed:?}: {}", s.prompt_text());
        assert_eq!(lines(&s), 0, "{typed:?}");
    }
}

/// A window or a polygon the routine begins itself takes one corner at each pause, also past a transparent command
/// the user runs in between.
#[test]
fn a_pause_for_a_corner_ends_with_that_corner() {
    for (given, typed) in [
        ("\"_W\" pause pause", &["0,0", "5,5"][..]),
        ("\"_W\" pause \"5,5\"", &["0,0"]),
        ("\"_W\" \"0,0\" pause", &["5,5"]),
        ("\"_WP\" pause pause pause \"\"", &["0,0", "9,0", "0,9"]),
        ("\"_W\" pause pause", &["'_zoom", "W", "-5,-5", "15,15", "0,0", "5,5"]),
        // a corner worked out by a CAL the routine starts, and by one the user starts
        ("\"_W\" \"'_CAL\" pause \"5,5\"", &["[0,0]"]),
        ("\"_W\" \"0,0\" \"'_CAL\" pause", &["[5,5]"]),
        ("\"_W\" pause \"5,5\"", &["'_CAL", "[0,0]"]),
    ] {
        let mut s = Session::new();
        s.script("LINE 1,1 2,2\n\nLINE 20,20 21,21\n\n").unwrap();
        s.cmdline(&format!("(command \"_.ERASE\" {given} \"\")")).unwrap();
        for t in typed {
            assert!(s.running.is_some(), "{given} {typed:?}: the routine waits before {t}");
            assert_eq!(lines(&s), 2, "{given} {typed:?}: nothing is erased before {t}");
            s.cmdline(t).unwrap();
        }
        assert!(s.running.is_none(), "{given} {typed:?}: {}", s.prompt_text());
        assert_eq!(lines(&s), 1, "{given} {typed:?}");
    }
}

/// `_G` asks for a name: a point there is refused, so it is not a corner a pause waits for.
#[test]
fn a_point_at_the_group_name_does_not_answer_a_pause() {
    let mut s = Session::new();
    s.script("LINE 1,1 2,2\n\nLINE 20,20 21,21\n\n").unwrap();
    s.cmdline("(command \"_.ERASE\" \"_G\" pause \"_L\" \"\")").unwrap();
    let asked = s.prompt_text();
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(1.0, 1.0))).unwrap();
    assert_eq!(s.prompt_text(), asked);
    assert!(s.running.is_some(), "the routine still waits for the name");
    assert_eq!(lines(&s), 2);
}

/// A pause that began inside `'CAL` is for CAL: when CAL ends with a value for a tracking point, a transparent command
/// the user starts next does not answer it.
#[test]
fn a_pause_begun_inside_cal_is_not_answered_by_a_later_transparent_command() {
    let mut s = Session::new();
    s.cmdline("(command \"_.LINE\" \"0,0\" \"_tk\" \"1,1\" \"'_cal\" pause \"\")").unwrap();
    for t in ["5", "'-PAN", "<90", "10"] {
        s.cmdline(t).unwrap();
    }
    assert_eq!(s.running.as_ref().map(|r| r.id.as_str()), Some("-pan"), "{}", s.prompt_text());
}

/// Points pending at a prompt belong to the space they were given in: after a switch of tab while a
/// transparent command runs, they do not come back.
#[test]
fn a_tab_switch_inside_a_transparent_command_drops_the_pending_points() {
    use cadcraft_engine::{doc::EntityKind, doc::Space, geom::Vec2};
    // The switch is made while ZOOM runs, and `end` is the line left on the layout.
    for (pending, then, end) in [
        ("ERASE -100,-100", "5,5\n\n", (3.0, 3.0)),
        ("ERASE W -100,-100", "5,5\n\n\n", (3.0, 3.0)),
        // LINE has a point of the Model tab, so it ends (#5072).
        ("LINE 0,0 M2P 10,10", "20,20\n", (3.0, 3.0)),
    ] {
        let mut s = Session::new();
        let layout = serde_json::json!({ "name": "Layout1" });
        s.execute("layout.set", &layout).unwrap();
        s.script("LINE 2,2 3,3\n\n").unwrap();
        s.execute("layout.set", &serde_json::json!({ "name": "Model" })).unwrap();
        s.script(&format!("{pending} 'ZOOM\n")).unwrap();
        s.execute("layout.set", &layout).unwrap();
        s.script("W 0,0 10,10\n").unwrap();
        s.script(then).unwrap();
        assert!(s.running.is_none(), "{pending}: {}", s.prompt_text());
        let store = s.doc().unwrap().space(&Space::Paper("Layout1".into())).unwrap();
        let ends: Vec<Vec2> = store.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.xy()) } else { None }).collect();
        assert!(matches!(ends.as_slice(), [e] if e.near(Vec2::new(end.0, end.1), 1e-9)), "{pending}: {ends:?}");
    }
}

/// A switch of space made while a transparent command runs clears the live window; one that ends in
/// the space it started in does not bring the saved window back, nor the point it was measured
/// from, and a `'CAL` value meant to complete it is not taken as a pick.
#[test]
fn a_space_switch_inside_a_transparent_command_drops_the_pending_points() {
    use cadcraft_engine::{doc::EntityKind, doc::Space, geom::Vec2};
    let layout = serde_json::json!({ "name": "Layout1" });
    let switches: [&[&str]; 2] = [&["Model", "Layout1"], &["pspace"]];
    for switch in switches {
        for (pending, transparent, answer, then, end) in [
            ("ERASE W -100,-100", "'ZOOM", "W 0,0 10,10\n", "5,5\n\n\n", (3.0, 3.0)),
            ("ERASE W -100,-100", "'CAL", "[2,2]\n", "\n", (3.0, 3.0)),
            ("LINE 0,0 M2P 10,10", "'ZOOM", "W 0,0 10,10\n", "20,20\n\n", (20.0, 20.0)),
        ] {
            let mut s = Session::new();
            s.execute("layout.set", &layout).unwrap();
            if pending.starts_with("ERASE") {
                s.script("LINE 2,2 3,3\n\n").unwrap();
            }
            s.script(&format!("{pending} {transparent}\n")).unwrap();
            for step in switch {
                match *step {
                    "pspace" => s.execute("pspace", &serde_json::Value::Null).unwrap(),
                    name => s.execute("layout.set", &serde_json::json!({ "name": name })).unwrap(),
                };
            }
            s.script(answer).unwrap();
            s.script(then).unwrap();
            // With nothing picked, ERASE keeps asking for objects.
            if transparent == "'CAL" {
                s.cancel();
            }
            assert!(s.running.is_none(), "{switch:?} {pending} {transparent}: {}", s.prompt_text());
            let store = s.doc().unwrap().space(&Space::Paper("Layout1".into())).unwrap();
            let ends: Vec<Vec2> = store.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.xy()) } else { None }).collect();
            assert!(matches!(ends.as_slice(), [e] if e.near(Vec2::new(end.0, end.1), 1e-9)), "{switch:?} {pending} {transparent}: {ends:?}");
        }
    }
}

/// A `'CAL` value meant for a point modifier that still waits for its point is no point of the
/// command once a switch of space has dropped the modifier.
#[test]
fn a_space_switch_drops_a_cal_value_meant_for_a_point_modifier() {
    use cadcraft_engine::{doc::EntityKind, doc::Space, geom::Vec2};
    let layout = serde_json::json!({ "name": "Layout1" });
    for (pending, answer) in [("LINE 0,0 FROM", "[10,10]"), ("LINE 0,0 .X", "[7,1]"), ("LINE 0,0 M2P", "[7,1]"), ("LINE 0,0 TK", "[7,1]")] {
        let mut s = Session::new();
        s.execute("layout.set", &layout).unwrap();
        s.script(&format!("{pending} 'CAL\n")).unwrap();
        s.execute("layout.set", &serde_json::json!({ "name": "Model" })).unwrap();
        s.execute("layout.set", &layout).unwrap();
        s.script(&format!("{answer}\n")).unwrap();
        // LINE still waits for its second point.
        s.cancel();
        let store = s.doc().unwrap().space(&Space::Paper("Layout1".into())).unwrap();
        let ends: Vec<Vec2> = store.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.xy()) } else { None }).collect();
        assert!(ends.is_empty(), "{pending}: {ends:?}");
    }
}

/// A value of `'CAL`'s that a tracking distance takes as a part of the point answers the routine's `pause` like the
/// same distance typed: the routine goes on, and what waits is its second `pause` (not the first, as before).
#[test]
fn a_cal_value_taken_by_tracking_leaves_the_pause_waiting() {
    for typed in [&["'CAL", "5"][..], &["5"]] {
        let mut s = Session::new();
        s.cmdline("(command \"_.LINE\" \"0,0\" \"TK\" \"10,10\" pause pause \"\")").unwrap();
        for t in typed {
            s.cmdline(t).unwrap();
        }
        // The first `pause` is answered; the second still waits, so Enter ends tracking with it and the routine ends.
        assert!(s.running.is_some(), "{typed:?}: {}", s.prompt_text());
        s.cmdline("").unwrap();
        assert!(s.running.is_none(), "{typed:?}: {}", s.prompt_text());
        assert_eq!(lines(&s), 1, "{typed:?}");
    }
}

/// Opening, closing or switching the Block Editor puts another drawing on show in the same space:
/// the points pending from the one before do not come back.
#[test]
fn the_block_editor_inside_a_transparent_command_drops_the_pending_points() {
    use cadcraft_engine::{doc::EntityKind, geom::Vec2};
    let json = |v: &str| serde_json::from_str::<serde_json::Value>(v).unwrap();
    // The block the editor starts on, and what a program runs while ZOOM does.
    for (from, id, params) in [(None, "bedit", r#"{"name": "A"}"#), (Some("A"), "bclose", "{}"), (Some("A"), "bedit", r#"{"name": "B"}"#)] {
        for (pending, then, end) in [
            ("ERASE -100,-100", "5,5\n\n", (3.0, 3.0)),
            ("ERASE W -100,-100", "5,5\n\n\n", (3.0, 3.0)),
            // LINE has a point of the other drawing, so it ends (#5072).
            ("LINE 0,0 M2P 10,10", "20,20\n", (3.0, 3.0)),
        ] {
            let mut s = Session::new();
            s.script("LINE 2,2 3,3\n\n").unwrap();
            for name in ["A", "B"] {
                s.execute("bedit", &serde_json::json!({ "name": name, "create": true })).unwrap();
                s.script("LINE 2,2 3,3\n\n").unwrap();
                s.execute("bclose", &json("{}")).unwrap();
            }
            if let Some(name) = from {
                s.execute("bedit", &serde_json::json!({ "name": name })).unwrap();
            }
            s.script(&format!("{pending} 'ZOOM\n")).unwrap();
            s.execute(id, &json(params)).unwrap();
            s.script("W 0,0 10,10\n").unwrap();
            s.script(then).unwrap();
            assert!(s.running.is_none(), "{id} {pending}: {}", s.prompt_text());
            let ends: Vec<Vec2> =
                s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Line(l) = &e.kind { Some(l.b.xy()) } else { None }).collect();
            assert!(ends.last().is_some_and(|e| e.near(Vec2::new(end.0, end.1), 1e-9)), "{from:?} {id} {pending}: {ends:?}");
        }
    }
}
