//! The templates that come with CADCraft (#1182), started from by name and chosen as the default.

use crate::temp_dir::TempDir;
use cadcraft_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn metric(s: &Session) -> bool {
    s.doc().unwrap().header.i64("MEASUREMENT", 0) == 1
}

/// The names of the templates marked as the default one.
fn marked(list: &Value) -> Vec<String> {
    list["templates"].as_array().unwrap().iter().filter(|t| t["default"] == json!(true)).map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_template_for_one_drawing_leaves_the_default_as_it_is() {
    let mut s = Session::empty();
    run(&mut s, "new", json!({ "template": "metric" }));
    assert!(metric(&s) && s.state().unwrap().path.is_none() && !s.state().unwrap().is_dirty());
    assert_eq!(marked(&run(&mut s, "template.list", json!({}))), ["Imperial"]);
    run(&mut s, "new", json!({}));
    assert!(!metric(&s));
}

/// The units in Options (MEASUREINIT) and the default template never say different things.
#[test]
fn the_default_template_and_the_units_of_new_drawings_agree() {
    let mut s = Session::empty();
    assert_eq!(marked(&run(&mut s, "template.default", json!({ "template": "Metric" }))), ["Metric"]);
    assert!(s.settings.measureinit);
    run(&mut s, "new", json!({}));
    assert!(metric(&s));
    run(&mut s, "options", json!({ "MEASUREINIT": 0 }));
    assert_eq!(marked(&run(&mut s, "template.list", json!({}))), ["Imperial"]);

    // Named in QNEWTEMPLATE a built-in template needs no file.
    run(&mut s, "options", json!({ "QNEWTEMPLATE": "metric" }));
    assert_eq!(marked(&run(&mut s, "template.list", json!({}))), ["Metric"]);
    run(&mut s, "new", json!({}));
    assert!(metric(&s));
}

/// The .dwt and .dxf files in the templates folder are listed whatever the default is. A default
/// kept elsewhere is listed while it is the default; a folder that can't be read says why.
#[test]
fn the_templates_folder_is_listed() {
    let dir = TempDir::new("template-folder");
    for name in ["plans.dwt", "Civil.DXF", "notes.txt", ".plans.dwt.cadcraft-lock", ".hidden.dwt"] {
        dir.file(name, "");
    }
    let names = |r: &Value| -> Vec<String> {
        r["templates"].as_array().unwrap().iter().filter(|t| t["path"].is_string()).map(|t| t["name"].as_str().unwrap().to_string()).collect()
    };
    let mut s = Session::empty();
    run(&mut s, "options", json!({ "TEMPLATEPATH": dir.path_str("") }));
    let r = run(&mut s, "template.list", json!({}));
    assert_eq!((names(&r), marked(&r)), (vec!["Civil.DXF".into(), "plans.dwt".into()], vec!["Imperial".into()]));

    let inside = dir.path_str("plans.dwt");
    let r = run(&mut s, "template.default", json!({ "template": inside }));
    assert_eq!((names(&r).len(), marked(&r)), (2, vec!["plans.dwt".into()]));
    let r = run(&mut s, "template.default", json!({ "template": "office/other.dwt" }));
    assert_eq!((names(&r).len(), marked(&r)), (3, vec!["other.dwt".into()]));
    let r = run(&mut s, "template.default", json!({ "template": "imperial" }));
    assert_eq!((names(&r).len(), marked(&r)), (2, vec!["Imperial".into()]));
    assert!(s.execute("template.default", &json!({})).is_err());

    run(&mut s, "options", json!({ "TEMPLATEPATH": dir.path_str("gone") }));
    let r = run(&mut s, "template.list", json!({}));
    assert!(names(&r).is_empty() && r["warning"].is_string(), "{r}");
}
