//! `--defaults FILE`: a text file of NAME=value lines sets QNEWTEMPLATE and DIMLAYER at start. The
//! file is read whole or not at all, only those two names are accepted, and it wins over the
//! profile for the names it holds.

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
        [Entry { name: "QNEWTEMPLATE", value: "C:\\Office Files\\Forgiarini.dwt".into() }, Entry { name: "DIMLAYER", value: "QUOTE".into() },]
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
        ("DIMLAYER=QUOTE\nOSMODE=0\n", "line 2: OSMODE is not a setting this file can hold"),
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

    let wrong = dir.file("wrong.defaults", "OSMODE=0\n");
    let err = launch_defaults::load(&mut s, std::path::Path::new(&wrong)).unwrap_err();
    assert!(err.contains("wrong.defaults") && err.contains("line 1"), "{err}");
    assert_eq!(var(&mut s, "DIMLAYER"), "QUOTE", "a bad file leaves the settings as they were");
}
