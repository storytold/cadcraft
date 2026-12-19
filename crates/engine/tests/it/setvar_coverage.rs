//! SETVAR/GETVAR cover the variables the commands keep in the drawing header with a default
//! (CIRCLERAD, OFFSETDIST, POLYSIDES, HPNAME…), TRANSPARENCYDISPLAY and the dimension variables in
//! `SETVAR ?`; values are checked; unknown variables still give an error.

use cadcraft_engine::Session;
use serde_json::{Value, json};

fn getvar(s: &mut Session, name: &str) -> Value {
    s.execute("getvar", &json!({ "name": name })).unwrap()["value"].clone()
}

fn setvar(s: &mut Session, name: &str, value: Value) -> bool {
    s.execute("setvar", &json!({ "name": name, "value": value })).is_ok()
}

#[test]
fn defaults_are_the_ones_the_commands_use() {
    let mut s = Session::new();
    for (name, v) in [
        ("POLYSIDES", json!(4)),
        ("OFFSETDIST", json!(-1.0)),
        ("OFFSETGAPTYPE", json!(0)),
        ("TRIMMODE", json!(1)),
        ("PROJMODE", json!(1)),
        ("EDGEMODE", json!(0)),
        ("HPDOUBLE", json!(0)),
        ("HPNAME", json!("ANSI31")),
        ("HPSCALE", json!(1.0)),
        ("HPSPACE", json!(1.0)),
        ("HPANG", json!(0.0)),
        ("DONUTID", json!(0.5)),
        ("DONUTOD", json!(1.0)),
        ("WIPEOUTFRAME", json!(1)),
        ("LWDEFAULT", json!(25)),
        ("LAYLOCKFADECTL", json!(50)),
        ("DIMASSOC", json!(2)),
        ("CPLOTSTYLE", json!("ByLayer")),
        ("TRANSPARENCYDISPLAY", json!(1)),
        ("PLOTTRANSPARENCYOVERRIDE", json!(1)),
    ] {
        assert_eq!(getvar(&mut s, name), v, "{name}");
    }
    // Lowercase names work; the list shows the new variables and the dimension variables.
    assert_eq!(getvar(&mut s, "circlerad"), json!(0.0));
    let all = cadcraft_engine::sysvars::list(&s);
    for n in ["POLYSIDES", "SPLINESEGS", "CHAMFERD", "TRANSPARENCYDISPLAY", "DIMASZ", "OSMODE", "CLAYER", "HPSPACE", "HPDOUBLE"] {
        assert!(all.get(n).is_some(), "{n} listed");
    }
}

#[test]
fn values_reach_the_commands() {
    let mut s = Session::new();
    assert!(setvar(&mut s, "POLYSIDES", json!(6)));
    s.cmdline("polygon").unwrap();
    assert!(s.current_prompt().unwrap().display().contains("<6>"), "{}", s.current_prompt().unwrap().display());
    s.cancel();
    assert!(setvar(&mut s, "HPANG", json!(30)));
    assert_eq!(getvar(&mut s, "HPANG").as_f64().unwrap().round(), 30.0, "degrees in, degrees out");
    assert!((s.doc().unwrap().header.f64("HPANG", 0.0) - 30f64.to_radians()).abs() < 1e-9, "kept in radians");
    // Typed at the command line.
    s.cmdline("setvar hpname net").unwrap();
    assert_eq!(getvar(&mut s, "HPNAME"), json!("NET"));
    s.cmdline("setvar transparencydisplay 0").unwrap();
    assert!(!s.settings.transparency_display);
    s.cmdline("setvar plottransparencyoverride 2").unwrap();
    assert_eq!(s.settings.plot_transparency_override, 2);
    for v in [-90, 0, 90] {
        assert!(setvar(&mut s, "LAYLOCKFADECTL", json!(v)), "LAYLOCKFADECTL {v}");
    }
    assert!(setvar(&mut s, "INSNAME", json!("Valve")));
    assert!(setvar(&mut s, "INSNAME", json!(".")));
    assert_eq!(getvar(&mut s, "INSNAME"), json!(""));
}

#[test]
fn fill_typed_options_update_the_drawing_variable() {
    let mut s = Session::new();
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(1));
    s.cmdline("FILL Off").unwrap();
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(0));
    assert!(s.current_prompt().is_none());

    s.cmdline("FILL").unwrap();
    let prompt = s.current_prompt().unwrap();
    assert_eq!(prompt.keywords, ["On", "Off"]);
    assert_eq!(prompt.default.as_deref(), Some("Off"));
    s.cmdline("").unwrap();
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(0));
    assert!(s.current_prompt().is_none());

    s.cmdline("FILL").unwrap();
    s.cmdline("maybe").unwrap();
    assert!(s.current_prompt().is_some());
    s.cancel();
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(0));

    s.cmdline("fill on").unwrap();
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(1));
    assert!(s.undo().unwrap().is_some());
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(0));
    assert!(s.undo().unwrap().is_some());
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(1));
}

#[test]
fn fill_json_uses_the_same_drawing_variable() {
    let mut s = Session::new();
    assert!(setvar(&mut s, "FILLMODE", json!(0)));
    assert_eq!(s.execute("fill", &json!({ "on": true })).unwrap()["on"], true);
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(1));
    assert!(s.execute("fill", &json!({})).is_err());
    assert!(s.execute("fill", &json!({ "on": "Off" })).is_err());
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(1));

    s.execute("fill", &json!({ "on": true })).unwrap();
    assert!(s.undo().unwrap().is_some());
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(0), "the repeated value creates no undo step");
    assert!(s.redo().unwrap().is_some());
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(1));
    assert_eq!(s.execute("fill", &json!({ "on": false })).unwrap()["on"], false);
    assert_eq!(getvar(&mut s, "FILLMODE"), json!(0));
}

#[test]
fn bad_values_and_unknown_names_are_refused() {
    let mut s = Session::new();
    for (name, v) in [
        ("POLYSIDES", json!(2)),
        ("POLYSIDES", json!(5000)),
        ("TRIMMODE", json!(3)),
        ("OFFSETGAPTYPE", json!(3)),
        ("LWDEFAULT", json!(26)),
        ("LAYLOCKFADECTL", json!(91)),
        ("LAYLOCKFADECTL", json!(-91)),
        ("HPSCALE", json!(0)),
        ("HPSPACE", json!(0)),
        ("HPDOUBLE", json!(2)),
        ("HPDOUBLE", json!(0.5)),
        ("HPNAME", json!("NO-SUCH-PATTERN")),
        ("DONUTOD", json!(0)),
        ("CIRCLERAD", json!(-1)),
        ("SPLINESEGS", json!(1e9)),
        ("TRANSPARENCYDISPLAY", json!(5)),
        ("PLOTTRANSPARENCYOVERRIDE", json!(3)),
        ("PLOTTRANSPARENCYOVERRIDE", json!(-1)),
        ("PLOTTRANSPARENCYOVERRIDE", json!("always")),
        ("PLOTTRANSPARENCYOVERRIDE", json!(1.5)),
        ("CHAMFERD", json!("abc")),
        ("CPLOTSTYLE", json!("Style 1")),
        ("OFFSETDIST", json!(f64::MAX.to_string() + "0")),
    ] {
        assert!(!setvar(&mut s, name, v.clone()), "{name} = {v} refused");
    }
    assert_eq!(getvar(&mut s, "POLYSIDES"), json!(4), "unchanged");
    assert!(cadcraft_engine::sysvars::is_read_only("cplotstyle"));
    assert!(s.execute("getvar", &json!({ "name": "NOSUCHVAR" })).is_err());
    s.cmdline("setvar nosuchvar").unwrap();
    assert!(s.log.iter().any(|l| l.contains("Unknown variable NOSUCHVAR")), "{:?}", s.log);
}

#[test]
fn metric_defaults() {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "MEASUREMENT", "value": 1 })).unwrap();
    assert_eq!(getvar(&mut s, "REVCLOUDARCLEN"), json!(15.0));
    assert_eq!(getvar(&mut s, "CMLSCALE"), json!(20.0));
    assert_eq!(getvar(&mut s, "CENTEREXE"), json!(3.5));
}
