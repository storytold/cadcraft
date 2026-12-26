//! One failing line costs that line, not the drawing (#1522): the rest of the script still runs,
//! the drawing is still written, and the exit status still reports the failure.

/// Runs a script on a new drawing and saves it: the exit status, stderr and the types of the
/// entities in the saved DXF.
fn run_script(name: &str, text: &str) -> (i32, String, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("cc-cli-scriptfail-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (script, drawing) = (dir.join("s.scr"), dir.join("out.dxf"));
    std::fs::write(&script, text).unwrap();
    let args = ["run", "--metric", "--script-file", script.to_str().unwrap(), "--save", drawing.to_str().unwrap()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cadcraft_cli::run(args, &mut out, &mut err);
    let saved = std::fs::read_to_string(&drawing).expect("the drawing is written");
    let _ = std::fs::remove_dir_all(&dir);
    (code, String::from_utf8_lossy(&err).into_owned(), entities(&saved))
}

/// The values after group code 0 in the ENTITIES section.
fn entities(dxf: &str) -> Vec<String> {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let pairs = lines.as_chunks::<2>().0.iter().map(|&[code, value]| (code, value));
    pairs
        .skip_while(|p| *p != ("2", "ENTITIES"))
        .take_while(|p| *p != ("0", "ENDSEC"))
        .filter(|(code, _)| *code == "0")
        .map(|(_, kind)| kind.to_string())
        .collect()
}

#[test]
fn a_bad_line_is_reported_and_the_rest_still_runs() {
    let (code, err, ents) = run_script("badline", "CIRCLE 5,5 2\nNOT_A_COMMAND\nLINE 0,0 10,0\n");
    assert_eq!(code, 1, "the failure is still reported: {err}");
    assert!(err.contains("script line 2: unknown command `NOT_A_COMMAND`"), "{err}");
    assert_eq!(ents, vec!["CIRCLE", "LINE"], "both good commands ran: {err}");
}

#[test]
fn bad_input_inside_a_command_fails_that_line_only() {
    // `abc` is no radius: line 1 fails and CIRCLE ends, so the LINE on line 2 is drawn as a line.
    let (code, err, ents) = run_script("badinput", "CIRCLE 5,5 abc\nLINE 0,0 10,0\n\n");
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("script line 1:"), "{err}");
    assert_eq!(ents, vec!["LINE"], "{err}");
}

#[test]
fn the_other_answers_of_a_failed_command_are_reported_as_skipped() {
    // As commands, `U` would undo the circle (#1528).
    let (code, err, ents) = run_script("answers", "CIRCLE 0,0 1\nLINE\n10,0\n20;0\nU\n20,0\n");
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("script line 4:") && err.contains("script line 5: skipped") && err.contains("script line 6: skipped"), "{err}");
    assert!(err.contains("1 line(s) failed, 2 skipped"), "{err}");
    assert_eq!(ents, vec!["CIRCLE"], "the drawing keeps the circle: {err}");
}

#[test]
fn an_unfinished_last_command_is_reported() {
    let (code, err, ents) = run_script("unfinished", "LINE 0,0 10,0\n\nCIRCLE 5,5\n");
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("script line 3:") && err.contains("CIRCLE"), "{err}");
    assert_eq!(ents, vec!["LINE"], "everything else is written: {err}");
}

#[test]
fn a_fully_good_script_still_exits_zero() {
    let (code, err, ents) = run_script("good", "CIRCLE 5,5 2\n");
    assert_eq!(code, 0, "{err}");
    assert_eq!(ents, vec!["CIRCLE"]);
}
