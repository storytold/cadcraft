//! A command that lists the parameter names it takes refuses any other name in its JSON form,
//! naming it, and still takes every form it documents (#1225).

use cadcraft_engine::{Session, command_specs};
use serde_json::{Value, json};

fn drawn(s: &Session) -> usize {
    s.doc().unwrap().model.iter().count()
}

#[test]
fn a_parameter_the_command_does_not_take_is_refused_by_name_and_draws_nothing() {
    let mut s = Session::new();
    for (cmd, key, params) in [
        ("line", "layer", json!({"points": [[0, 30], [5, 30]], "layer": "0"})),
        ("line", "zzz", json!({"points": [[0, 30], [5, 30]], "zzz": 1})),
        ("leader", "dimStyle", json!({"points": [[0, 30], [5, 30]], "dimStyle": "Standard"})),
    ] {
        let err = s.execute(cmd, &params).expect_err("an unknown parameter is an error").to_string();
        assert!(err.contains(&format!("`{key}`")), "the error names `{key}`: {err}");
        assert_eq!(drawn(&s), 0, "nothing is drawn for {params}");
    }
}

/// The documented forms of every command that lists its names, each optional parameter included.
fn documented() -> Vec<(&'static str, Value)> {
    vec![
        ("line", json!({"points": [[0, 0], [5, 0], [5, 5]], "closed": true})),
        ("pline", json!({"vertices": [[0, 0], [5, 0]], "closed": false, "width": 1})),
        ("pline", json!({"points": [[0, 0], [5, 0]]})),
        ("arc", json!({"p1": [0, 0], "p2": [1, 1], "p3": [2, 0]})),
        ("arc", json!({"center": [0, 0], "radius": 1, "start": 0, "end": 90})),
        ("polygon", json!({"sides": 5, "center": [0, 0], "radius": 1, "inscribed": true, "angle": 10})),
        ("polygon", json!({"sides": 5, "edge": [[0, 0], [1, 0]]})),
        ("ellipse", json!({"center": [0, 0], "major": [2, 0], "ratio": 0.5, "start": 0, "end": 90})),
        ("ellipse", json!({"isocircle": {"center": [0, 0], "radius": 1, "plane": "top"}})),
        ("point", json!({"at": [0, 0]})),
        ("point", json!({"points": [[0, 0]]})),
        ("point.multiple", json!({"points": [[0, 0], [1, 1]]})),
        ("xline", json!({"base": [0, 0], "through": [1, 0]})),
        ("xline", json!({"base": [0, 0], "angle": 30})),
        ("xline", json!({"base": [0, 0], "hor": true})),
        ("xline", json!({"base": [0, 0], "ver": true})),
        ("xline", json!({"vertex": [0, 0], "start": [1, 0], "end": [0, 1]})),
        ("xline", json!({"handle": "LINE", "distance": 1, "side": [0, 9]})),
        ("xline", json!({"handle": "LINE", "through": [0, 9]})),
        ("ray", json!({"base": [0, 0], "through": [1, 0]})),
        (
            "spline",
            json!({"fit": [[0, 0], [1, 1], [2, 0]], "closed": false, "knots": "chord", "startTangent": [1, 0], "endTangent": [1, 0], "tolerance": 0}),
        ),
        ("spline", json!({"control": [[0, 0], [1, 1], [2, 0], [3, 1]], "degree": 3})),
        ("spline", json!({"object": true, "handles": ["PLINE"]})),
        ("donut", json!({"center": [0, 0], "inside": 1, "outside": 2})),
        ("solid", json!({"points": [[0, 0], [1, 0], [0, 1]]})),
        (
            "mtext",
            json!({"at": [0, 0], "text": "a", "height": 1, "width": 9, "attach": 1, "rotation": 0, "style": "Standard", "lineSpacing": 1,
                   "lineSpacingExact": false, "indent": 1, "firstIndent": 1, "rightIndent": 1, "tabs": [4], "align": "left",
                   "columns": {"type": "static", "count": 2, "gutter": 1, "height": 5}}),
        ),
        ("mtext", json!({"at": [0, 0], "text": "a", "justify": "TL", "list": "bullet"})),
        ("mleader", json!({"points": [[0, 0], [5, 5]], "text": "a", "leaderType": "straight"})),
        ("mleader", json!({"points": [[0, 0], [5, 5]], "block": "B", "blockAttach": "center"})),
        ("leader", json!({"points": [[0, 0], [5, 5]], "text": "a"})),
        ("qleader", json!({"points": [[0, 0], [5, 5]], "width": 0, "text": "a"})),
    ]
}

#[test]
fn every_command_that_lists_its_names_takes_the_forms_it_documents() {
    let forms = documented();
    for spec in command_specs().iter().filter(|c| c.takes.is_some()) {
        assert!(forms.iter().any(|(cmd, _)| *cmd == spec.id), "add the documented forms of `{}` to this test", spec.id);
    }
    for (cmd, mut params) in forms {
        let mut s = Session::new();
        let line = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap()["handles"][0].clone();
        let pline = s.execute("pline", &json!({"vertices": [[0, 0], [5, 0], [5, 5]]})).unwrap()["handle"].clone();
        let circle = s.execute("circle", &json!({"center": [0, 0], "radius": 1})).unwrap()["handle"].clone();
        s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [circle]})).unwrap();
        if params["handle"] == "LINE" {
            params["handle"] = line;
        }
        if params["handles"][0] == "PLINE" {
            params["handles"][0] = pline;
        }
        if let Err(e) = s.execute(cmd, &params) {
            panic!("`{cmd}` refuses {params}: {e}");
        }
    }
}
