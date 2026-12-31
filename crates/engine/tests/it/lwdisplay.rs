//! $LWDISPLAY is saved in the drawing, not in the session (#1321).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, HVal};
use serde_json::{Value, json};

fn shown(s: &mut Session) -> Value {
    s.execute("getvar", &json!({"name": "LWDISPLAY"})).unwrap()["value"].clone()
}

#[test]
fn lineweight_display_belongs_to_the_drawing() {
    let mut d = Drawing::new_imperial();
    d.header.set("LWDISPLAY", HVal::Int(1));
    let mut s = Session::empty();
    s.open_drawing(d, "loaded", None);
    let loaded = s.active;
    assert_eq!(shown(&mut s), json!(1));
    s.new_drawing(true);
    assert_eq!(shown(&mut s), json!(0));
    s.execute("document.switch", &json!({"index": loaded})).unwrap();
    assert_eq!(shown(&mut s), json!(1));
    s.execute("lwdisplay", &json!({"on": false})).unwrap();
    assert_eq!(s.doc().unwrap().header.i64("LWDISPLAY", -1), 0, "the toggle is saved with the drawing");
}

#[test]
fn lineweight_display_leaves_a_running_command_and_old_profiles_alone() {
    let mut s = Session::new();
    // A profile saved when this was a session setting must not edit the drawing on start.
    cadcraft_engine::cmd::options::restore(&mut s, &json!({"LWDISPLAY": 1}));
    assert_eq!(shown(&mut s), json!(0));
    assert!(!s.state().unwrap().is_dirty());
    for line in ["LINE", "0,0", "10,0"] {
        s.cmdline(line).unwrap();
    }
    s.execute("lwdisplay", &json!({})).unwrap();
    for line in ["10,10", ""] {
        s.cmdline(line).unwrap();
    }
    assert_eq!(shown(&mut s), json!(1));
    assert_eq!(s.doc().unwrap().model.len(), 2, "the toggle must not end the LINE command");
}

#[test]
fn a_padded_name_in_an_old_profile_is_ignored_too() {
    let mut s = Session::new();
    cadcraft_engine::cmd::options::restore(&mut s, &json!({" lwdisplay ": 1}));
    assert_eq!(shown(&mut s), json!(0));
    assert!(!s.state().unwrap().is_dirty());
}

#[test]
fn lineweight_display_is_unavailable_with_no_drawing() {
    let s = Session::empty();
    let spec = cadcraft_engine::cmd::find_command("lwdisplay").unwrap();
    assert!((spec.enabled)(&s).is_err());
}

/// Loading does not repair constraints, so a display toggle must not solve them either.
#[test]
fn lineweight_display_moves_no_geometry_under_unsatisfied_constraints() {
    let mut flat = Session::new();
    flat.script("LINE 0,0 10,0\n\n").unwrap();
    let line = flat.doc().unwrap().model.iter().next().unwrap().handle;
    flat.execute("gchorizontal", &json!({"h1": line.hex()})).unwrap();
    let mut sloped = Session::new();
    sloped.script("LINE 0,0 10,3\n\n").unwrap();
    let mut d = sloped.doc().unwrap().clone();
    d.constraints = flat.doc().unwrap().constraints.clone();
    assert!(!d.constraints.is_empty());
    let model = d.model.clone();
    let mut s = Session::empty();
    s.open_drawing(d, "loaded", None);
    s.execute("lwdisplay", &json!({})).unwrap();
    assert!(s.doc().unwrap().model == model, "the command moved geometry");
    s.execute("setvar", &json!({"name": "LWDISPLAY", "value": 0})).unwrap();
    assert!(s.doc().unwrap().model == model, "SETVAR moved geometry");
    s.cmdline("LWDISPLAY").unwrap();
    assert!(s.doc().unwrap().model == model, "the typed command moved geometry");
}
