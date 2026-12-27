//! LAYERP puts a layer back on its linetype under the name the linetype has now, not the one it had
//! when the layers were copied (#4776). LAYUNISO leaves the linetype as it is.

use cadcraft_engine::Session;
use serde_json::json;

#[test]
fn a_layer_put_back_names_the_renamed_linetype() {
    for back in ["layerp", "layuniso"] {
        let mut s = Session::new();
        s.execute("linetype", &json!({ "load": "DASHED" })).unwrap();
        s.execute("layer.new", &json!({ "name": "GUIDE", "linetype": "DASHED" })).unwrap();
        // LAYISO of the point's layer turns GUIDE off and keeps both copies of the layers.
        s.execute("point", &json!({ "at": [5, 5] })).unwrap();
        let point = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
        s.execute("layiso", &json!({ "handles": [point] })).unwrap();
        s.execute("rename", &json!({ "table": "linetype", "from": "DASHED", "to": "TIRETS" })).unwrap();
        s.execute(back, &json!({})).unwrap();
        let d = s.doc().unwrap();
        let guide = d.layer("GUIDE").unwrap();
        assert!(guide.on, "{back} put GUIDE back");
        assert!(d.linetype(&guide.linetype).is_some(), "{back}: GUIDE is on {}, which the drawing has", guide.linetype);
        assert!(!guide.linetype.eq_ignore_ascii_case("Continuous"), "{back}: GUIDE keeps its dashes");
    }
}
