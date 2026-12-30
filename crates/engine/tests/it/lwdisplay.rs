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
