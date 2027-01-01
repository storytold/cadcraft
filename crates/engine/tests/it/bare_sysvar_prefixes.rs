//! A system variable typed by its bare name takes the `_` and `.` prefixes a command takes, as
//! scripts written for any interface language spell it.

use cadcraft_engine::Session;
use serde_json::{Value, json};

fn getvar(s: &mut Session, name: &str) -> Value {
    s.execute("getvar", &json!({ "name": name })).unwrap()["value"].clone()
}

#[test]
fn a_script_sets_a_variable_written_with_a_command_prefix() {
    for name in ["_osmode", "._osmode", "_.OSMODE", ".osmode"] {
        // The value on the same line, and on the next one.
        for separator in [" ", "\n"] {
            let mut s = Session::new();
            s.script(&format!("{name}{separator}512\n")).unwrap_or_else(|e| panic!("{name:?}: {e}"));
            assert_eq!(getvar(&mut s, "OSMODE"), json!(512), "{name:?} {separator:?} {:?}", s.log);
        }
    }
    let mut s = Session::new();
    s.script("_attdia\n0\n_filedia 0\n").unwrap();
    assert_eq!((getvar(&mut s, "ATTDIA"), getvar(&mut s, "FILEDIA")), (json!(0), json!(0)), "{:?}", s.log);
}

#[test]
fn a_prefixed_variable_is_set_while_a_command_runs() {
    let mut s = Session::new();
    s.cmdline("LINE").unwrap();
    s.cmdline("'_osmode").unwrap();
    s.cmdline("512").unwrap();
    assert_eq!(getvar(&mut s, "OSMODE"), json!(512), "{:?}", s.log);
    assert!(s.prompt_text().contains("first point"), "LINE goes on: {}", s.prompt_text());
}

/// A dash asks for a command's command-line form; a variable has none.
#[test]
fn a_dashed_variable_name_is_still_unknown() {
    let mut s = Session::new();
    assert!(s.script("-osmode 512\n").is_err());
    assert!(s.script("_-osmode 512\n").is_err());
}
