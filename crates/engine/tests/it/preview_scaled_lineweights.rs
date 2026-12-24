//! The plot preview draws lineweights as the plot does: at their own width whatever the plot
//! scale, or in proportion to it when that is asked for ("Scale lineweights with the plot").

use cadcraft_engine::Session;
use serde_json::{Value, json};

fn preview(s: &mut Session, params: Value) -> String {
    s.execute("preview", &params).unwrap()["data"].as_str().unwrap().to_string()
}

#[test]
fn a_scaled_line_looks_as_wide_as_the_plot_scale_makes_it() {
    // One line of `mm` across Model, previewed at half size.
    let half = |mm: f64, scaled: bool| {
        let mut s = Session::new();
        let r = s.execute("line", &json!({"points": [[0, 0], [100, 0]]})).unwrap();
        s.execute("properties.set", &json!({"handles": r["handles"], "lineweight": mm})).unwrap();
        preview(&mut s, json!({"layout": "Model", "paper": "A4", "fit": false, "scale": 0.5, "scaleLineweights": scaled}))
    };
    assert_eq!(half(2.0, true), half(1.0, false), "2 mm scaled by a half is 1 mm");
    assert_ne!(half(2.0, true), half(2.0, false));
}

#[test]
fn a_layouts_page_setup_decides_unless_the_call_does() {
    let mut s = Session::new();
    s.execute("layout", &json!({"option": "set", "name": "Layout1"})).unwrap();
    let r = s.execute("line", &json!({"points": [[0, 0], [100, 100]]})).unwrap();
    s.execute("properties.set", &json!({"handles": r["handles"], "lineweight": 2.0})).unwrap();
    let kept = preview(&mut s, json!({"scale": 0.5}));
    s.execute("pagesetup", &json!({"layout": "Layout1", "scaleLineweights": true})).unwrap();
    assert_ne!(preview(&mut s, json!({"scale": 0.5})), kept, "the page setup asks for it");
    assert_eq!(preview(&mut s, json!({"scale": 0.5, "scaleLineweights": false})), kept, "the call says otherwise");
}
