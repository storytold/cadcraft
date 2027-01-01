//! `--defaults FILE`: a text file of NAME=value lines sets profile variables at start. The
//! file is read whole or not at all, any profile variable but the drawing's own is accepted, and it
//! wins over the profile for the names it holds.

use cadcraft_engine::Session;
use cadcraft_engine::launch_defaults::{self, Entry};
use serde_json::json;

use crate::temp_dir::TempDir;

fn var(s: &mut Session, name: &str) -> String {
    s.execute("getvar", &json!({ "name": name })).unwrap()["value"].as_str().unwrap().to_string()
}

#[test]
fn lines_are_read_with_comments_quotes_spaces_a_byte_order_mark_and_any_case() {
    let text = "\u{feff}# the office start\r\n\r\n; another comment\r\n  qnewtemplate = \"C:\\Office Files\\Forgiarini.dwt\"  \r\nDIMLAYER=QUOTE\r\n";
    let entries = launch_defaults::parse(text).unwrap();
    assert_eq!(
        entries,
        [
            Entry { name: "QNEWTEMPLATE", value: "C:\\Office Files\\Forgiarini.dwt".into(), line: 4 },
            Entry { name: "DIMLAYER", value: "QUOTE".into(), line: 5 },
        ]
    );
    // An empty file, or one of comments only, holds nothing and is not an error.
    assert!(launch_defaults::parse("").unwrap().is_empty());
    assert!(launch_defaults::parse("# nothing\n").unwrap().is_empty());
}

#[test]
fn a_bad_line_is_named_and_sets_nothing() {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "DIMLAYER", "value": "KEEP" })).unwrap();
    for (text, wants) in [
        ("DIMLAYER=QUOTE\nno equals sign\n", "line 2: expected NAME=value"),
        ("DIMLAYER=QUOTE\nNOSUCH=0\n", "line 2: NOSUCH is not a profile setting"),
        ("DIMLAYER=QUOTE\nSNAPUNIT=5\n", "line 2: SNAPUNIT belongs to the drawing"),
        ("DIMLAYER=QUOTE\nDIMLAYER=OTHER\n", "line 2: DIMLAYER is set twice"),
        ("QNEWTEMPLATE=a.dwt\nDIMLAYER=a|b\n", "line 2: \"a|b\" is not a valid layer name"),
        // A quote opens or closes a value, never half of one: the rest of the file does not apply either.
        ("DIMLAYER=NEW\nQNEWTEMPLATE=\"office.dwt\n", "line 2: QNEWTEMPLATE has an unmatched quote"),
        ("DIMLAYER=NEW\nQNEWTEMPLATE=office.dwt\"\n", "line 2: QNEWTEMPLATE has an unmatched quote"),
        ("QNEWTEMPLATE=\"\n", "line 1: QNEWTEMPLATE has an unmatched quote"),
    ] {
        let err = launch_defaults::apply(&mut s, text).unwrap_err();
        assert!(err.contains(wants), "{text:?}: {err}");
        // The good line before the bad one was not applied either.
        assert_eq!(var(&mut s, "DIMLAYER"), "KEEP", "{text:?}");
        assert_eq!(var(&mut s, "QNEWTEMPLATE"), "", "{text:?}");
    }
}

#[test]
fn a_name_in_the_file_wins_over_the_profile_and_a_name_left_out_is_not_touched() {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "DIMLAYER", "value": "MINE" })).unwrap();
    s.execute("setvar", &json!({ "name": "QNEWTEMPLATE", "value": "my.dwt" })).unwrap();

    let set = launch_defaults::apply(&mut s, "DIMLAYER=QUOTE\n").unwrap();
    assert_eq!(set, ["DIMLAYER"]);
    assert_eq!(var(&mut s, "DIMLAYER"), "QUOTE", "the file's value replaces the profile's");
    assert_eq!(var(&mut s, "QNEWTEMPLATE"), "my.dwt", "a name the file does not hold keeps its value");

    // An empty value clears the setting; a dot is the same as empty, as in QNEWTEMPLATE itself.
    launch_defaults::apply(&mut s, "DIMLAYER=\nQNEWTEMPLATE=.\n").unwrap();
    assert_eq!((var(&mut s, "DIMLAYER"), var(&mut s, "QNEWTEMPLATE")), (String::new(), String::new()));
}

#[test]
fn a_file_on_disk_is_read_and_a_bad_one_names_itself() {
    let dir = TempDir::new("launch-defaults");
    let good = dir.file("office.defaults", "DIMLAYER=QUOTE\n");
    let mut s = Session::new();
    assert_eq!(launch_defaults::load(&mut s, std::path::Path::new(&good)).unwrap(), ["DIMLAYER"]);
    assert_eq!(var(&mut s, "DIMLAYER"), "QUOTE");

    let missing = dir.path_str("absent.defaults");
    let err = launch_defaults::load(&mut s, std::path::Path::new(&missing)).unwrap_err();
    assert!(err.contains("absent.defaults"), "{err}");

    let binary = dir.file("binary.defaults", [0xff, 0xfe, 0x00, 0x80]);
    let err = launch_defaults::load(&mut s, std::path::Path::new(&binary)).unwrap_err();
    assert!(err.contains("binary.defaults") && err.contains("UTF-8"), "{err}");

    let huge = dir.file("huge.defaults", vec![b'#'; 70 * 1024]);
    let err = launch_defaults::load(&mut s, std::path::Path::new(&huge)).unwrap_err();
    assert!(err.contains("huge.defaults"), "{err}");

    let wrong = dir.file("wrong.defaults", "NOSUCH=0\n");
    let err = launch_defaults::load(&mut s, std::path::Path::new(&wrong)).unwrap_err();
    assert!(err.contains("wrong.defaults") && err.contains("line 1"), "{err}");
    assert_eq!(var(&mut s, "DIMLAYER"), "QUOTE", "a bad file leaves the settings as they were");
}

fn value(s: &mut Session, name: &str) -> serde_json::Value {
    s.execute("getvar", &json!({ "name": name })).unwrap()["value"].clone()
}

#[test]
fn any_profile_variable_can_be_set_and_a_value_the_variable_refuses_sets_nothing() {
    let mut s = Session::new();
    let (osmode, pickbox, ortho) = (value(&mut s, "OSMODE"), value(&mut s, "PICKBOX"), value(&mut s, "ORTHOMODE"));
    let set = launch_defaults::apply(&mut s, "OSMODE=33\nPICKBOX=7\nORTHOMODE=1\nPOLARADDANG=15;30\n").unwrap();
    assert_eq!(set, ["OSMODE", "PICKBOX", "ORTHOMODE", "POLARADDANG"]);
    assert_eq!(value(&mut s, "OSMODE"), json!(33));
    assert_eq!(value(&mut s, "PICKBOX"), json!(7.0));
    assert_eq!(value(&mut s, "ORTHOMODE"), json!(1));
    assert_eq!(var(&mut s, "POLARADDANG"), "15;30");

    // The variable says no to a value out of its range or not a number: the lines before it are
    // not kept, and the message names the line and the variable.
    let mut s = Session::new();
    let err = launch_defaults::apply(&mut s, "OSMODE=33\nPICKBOX=7\nGRIPS=9\n").unwrap_err();
    assert!(err.contains("line 3") && err.contains("GRIPS"), "{err}");
    let err = launch_defaults::apply(&mut s, "OSMODE=33\nPICKBOX=wide\n").unwrap_err();
    assert!(err.contains("line 2") && err.contains("PICKBOX"), "{err}");
    assert_eq!((value(&mut s, "OSMODE"), value(&mut s, "PICKBOX"), value(&mut s, "ORTHOMODE")), (osmode, pickbox, ortho));
}

#[test]
fn a_text_variable_stays_text_when_its_value_looks_like_a_number() {
    let mut s = Session::new();
    launch_defaults::apply(&mut s, "QNEWTEMPLATE=2024\nDIMLAYER=1\n").unwrap();
    assert_eq!((var(&mut s, "QNEWTEMPLATE"), var(&mut s, "DIMLAYER")), ("2024".to_string(), "1".to_string()));
}

#[test]
fn the_template_file_holds_every_name_and_gives_the_same_settings_back() {
    let mut s = Session::new();
    launch_defaults::apply(&mut s, "OSMODE=33\nPICKBOX=7\nGRIDMODE=1\nPOLARADDANG=15;30\nQNEWTEMPLATE=office.dwt\nDIMLAYER=QUOTE\n").unwrap();
    // A layer name with spaces at its ends is a different layer from the trimmed one.
    s.execute("layer.new", &json!({ "name": " Dims " })).unwrap();
    s.execute("setvar", &json!({ "name": "DIMLAYER", "value": " Dims " })).unwrap();
    let text = launch_defaults::template(&s);
    // Every name the file accepts is in it, and none that it refuses.
    let names: Vec<String> = launch_defaults::parse(&text).unwrap().iter().map(|e| e.name.to_string()).collect();
    assert_eq!(names, launch_defaults::accepts().map(str::to_string).collect::<Vec<_>>());
    assert!(!text.contains("SNAPUNIT"));

    let mut fresh = Session::new();
    launch_defaults::apply(&mut fresh, &text).unwrap();
    for name in launch_defaults::accepts() {
        assert_eq!(value(&mut fresh, name), value(&mut s, name), "{name}");
    }
}

#[test]
fn a_text_value_that_reads_as_a_number_is_kept_as_text_for_every_variable_that_holds_text() {
    let s = Session::new();
    let text_vars: Vec<&str> = launch_defaults::accepts().filter(|n| cadcraft_engine::sysvars::get(&s, n).is_some_and(|v| v.is_string())).collect();
    assert!(text_vars.contains(&"QNEWTEMPLATE") && text_vars.contains(&"DIMLAYER"), "{text_vars:?}");
    for name in text_vars {
        let mut s = Session::new();
        // A value this variable accepts as text stays text; one it refuses names the line, never a type error.
        match launch_defaults::apply(&mut s, &format!("{name}=2024\n")) {
            Ok(_) => assert_eq!(var(&mut s, name), "2024", "{name}"),
            Err(e) => assert!(e.contains("line 1") && e.contains(name), "{name}: {e}"),
        }
    }
}

#[test]
fn a_comment_after_an_unquoted_value_is_refused_and_a_quoted_one_is_kept() {
    let mut s = Session::new();
    for text in ["QNEWTEMPLATE=office.dwt # office\n", "QNEWTEMPLATE=office.dwt ; office\n", "DIMLAYER=QUOTE\t# dims\n"] {
        let err = launch_defaults::apply(&mut s, text).unwrap_err();
        assert!(err.contains("line 1") && err.contains("comment"), "{text:?}: {err}");
    }
    assert_eq!(var(&mut s, "QNEWTEMPLATE"), "", "a refused file sets nothing");
    // Without a space before it the mark is part of the value (a path such as C:\a#b.dwt), and quotes keep any.
    launch_defaults::apply(&mut s, "QNEWTEMPLATE=\"C:\\a #b.dwt\"\nDIMLAYER=A#B\n").unwrap();
    assert_eq!((var(&mut s, "QNEWTEMPLATE"), var(&mut s, "DIMLAYER")), ("C:\\a #b.dwt".to_string(), "A#B".to_string()));
    // The template writes such a value in quotes, so it reads back.
    let mut fresh = Session::new();
    launch_defaults::apply(&mut fresh, &launch_defaults::template(&s)).unwrap();
    assert_eq!(var(&mut fresh, "QNEWTEMPLATE"), "C:\\a #b.dwt");
}

#[test]
fn a_value_with_a_line_break_is_left_out_of_the_template_and_the_file_still_reads() {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "QNEWTEMPLATE", "value": "a\nb.dwt" })).unwrap();
    let text = launch_defaults::template(&s);
    assert!(text.contains("QNEWTEMPLATE is not written"), "{text}");
    let mut fresh = Session::new();
    launch_defaults::apply(&mut fresh, &text).unwrap();
    assert_eq!(var(&mut fresh, "QNEWTEMPLATE"), "");
}

#[test]
fn a_long_name_is_cut_in_the_message() {
    let err = launch_defaults::parse(&format!("{}=1\n", "X".repeat(5000))).unwrap_err();
    assert!(err.contains("line 1") && err.len() < 300, "{} bytes", err.len());
}

#[test]
fn an_lwdisplay_line_from_an_older_template_is_skipped_with_a_warning() {
    let mut s = Session::new();
    let set = launch_defaults::apply(&mut s, "LWDISPLAY=1\nDIMLAYER=QUOTE\n").unwrap();
    assert_eq!(set, ["DIMLAYER"]);
    assert_eq!(var(&mut s, "DIMLAYER"), "QUOTE", "the rest of the file still applies");
    assert!(s.log.iter().any(|m| m.contains("line 1: LWDISPLAY")), "the user is told the line was skipped");
}
