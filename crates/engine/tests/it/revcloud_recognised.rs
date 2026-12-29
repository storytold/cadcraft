//! Readers recognise a saved revision cloud (#1570): a closed polyline with `RevcloudProps`
//! xdata whose every arc has bulge 0.520567 (they accept 0.02 either way; 0.5 was just outside).

use cadcraft_engine::doc::{Drawing, EntityKind, Handle, RawTag};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

const BULGE: f64 = 0.520567050552;

fn h(v: &Value) -> Handle {
    v["handle"].as_str().and_then(Handle::parse_hex).unwrap()
}

fn last(s: &Session) -> Handle {
    s.doc().unwrap().model.iter().last().map(|e| e.handle).unwrap()
}

/// Types `lines` at the command line and returns the one entity that run created. The prompt
/// sequence must have finished: a stale script leaves a prompt waiting, and `last` would then be
/// the previous entity, whose XDATA this test would wrongly accept. Counts new handles, not
/// entities: Object mode erases the picked shape as it adds the cloud.
fn typed_cloud(s: &mut Session, lines: &[&str]) -> Handle {
    let before: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
    for l in lines {
        s.cmdline(l).unwrap();
    }
    assert!(!s.prompting(), "{lines:?} left a prompt waiting: {}", s.prompt_text());
    let new: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).filter(|h| !before.contains(h)).collect();
    assert_eq!(new.len(), 1, "{lines:?} must create exactly one entity, got {new:?}");
    assert_eq!(last(s), new[0], "{lines:?}: the new cloud must be the last entity");
    new[0]
}

fn props(xdata: &[RawTag]) -> Vec<(i32, String)> {
    let start = xdata.iter().position(|t| t.code == 1001 && t.value == "RevcloudProps").expect("RevcloudProps xdata");
    xdata[start..].iter().take_while(|t| t.code != 1001 || t.value == "RevcloudProps").map(|t| (t.code, t.value.trim().to_string())).collect()
}

/// The cloud `h` is what readers take for a cloud: closed, cloud bulges, `RevcloudProps`.
fn assert_cloud(d: &Drawing, h: Handle, arc_len: f64) {
    let e = d.entity(h).unwrap();
    let EntityKind::LwPolyline(p) = &e.kind else { panic!("{:?}", e.kind) };
    assert!(p.closed);
    assert!(p.vertices.iter().all(|v| (v.bulge.abs() - BULGE).abs() < 1e-9), "{:?}", p.vertices);
    let x = props(&e.common.xdata);
    assert_eq!(x.len(), 3, "{x:?}");
    assert_eq!(x[1], (1070, "0".to_string()));
    assert_eq!(x[2].0, 1040);
    assert!((x[2].1.parse::<f64>().unwrap() - arc_len).abs() < 1e-12, "{x:?}");
}

#[test]
fn every_way_of_drawing_a_cloud_is_recognised() {
    let mut s = Session::new();
    let rect = h(&s.execute("revcloud", &json!({"p1": [0, 0], "p2": [100, 50], "arcLength": 15})).unwrap());
    let poly = h(&s.execute("revcloud.polygonal", &json!({"points": [[0, 0], [0, 30], [30, 0]], "arcLength": 5})).unwrap());
    let rev = h(&s.execute("revcloud.freehand", &json!({"freehand": [[0, 0], [50, 0], [50, 50]], "arcLength": 10, "reverse": true})).unwrap());
    let circle = h(&s.execute("circle", &json!({"center": [200, 0], "radius": 20})).unwrap());
    let obj = h(&s.execute("revcloud", &json!({"handle": circle, "arcLength": 4})).unwrap());
    // Arc length asks the minimum and then the maximum (#1714).
    let typed = typed_cloud(&mut s, &["revcloud a 2 2", "300,0 320,10"]);
    s.execute("rectang", &json!({"p1": [400, 0], "p2": [420, 20]})).unwrap();
    // Object then asks "Reverse direction" after the pick.
    let picked = typed_cloud(&mut s, &["revcloud a 3 3 o 400,10 n"]);
    let d = s.doc().unwrap();
    for (h, a) in [(rect, 15.0), (poly, 5.0), (rev, 10.0), (obj, 4.0), (typed, 2.0), (picked, 3.0)] {
        assert_cloud(d, h, a);
    }
    let EntityKind::LwPolyline(p) = &d.entity(rev).unwrap().kind else { panic!() };
    assert!(p.vertices.iter().all(|v| v.bulge < 0.0), "a reversed cloud keeps its arcs turned inward");
}

/// A selection set saved in another tab can hold objects of that space (#4971): a cloud is made only
/// of one in the current space, and DELOBJ erases only that one.
#[test]
fn a_cloud_is_made_only_of_an_object_in_the_current_space() {
    for delobj in [0, 1] {
        let mut s = Session::new();
        s.execute("setvar", &json!({"name": "DELOBJ", "value": delobj})).unwrap();
        let elsewhere = h(&s.execute("rectang", &json!({"p1": [0, 0], "p2": [100, 50]})).unwrap());
        s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
        let line = s.execute("line", &json!({"points": [[0, 0], [50, 0]]})).unwrap()["handles"][0].as_str().and_then(Handle::parse_hex).unwrap();
        let here = h(&s.execute("circle", &json!({"center": [50, 50], "radius": 20})).unwrap());
        let second = h(&s.execute("circle", &json!({"center": [150, 50], "radius": 10})).unwrap());
        let before = s.doc().unwrap().entity_count();

        // Only an object of another space: refused, and nothing is changed.
        s.execute("revcloud", &json!({"handle": elsewhere.hex(), "arcLength": 5})).unwrap_err();
        s.cmdline("revcloud a 5 5 o").unwrap();
        let _ = s.input(Input::Pick(vec![elsewhere]));
        assert!(s.prompt_text().contains("Select object"), "DELOBJ {delobj}: asks again: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().entity_count(), before, "DELOBJ {delobj}");
        assert!(s.doc().unwrap().entity(elsewhere).is_some(), "DELOBJ {delobj}");

        // Left for another tab before the last question: the same, and it asks for an object again.
        s.input(Input::Pick(vec![here])).unwrap();
        s.execute("layout.set", &json!({"name": "Model"})).unwrap();
        let _ = s.input(Input::Keyword("No".into()));
        assert!(s.prompt_text().contains("Select object"), "DELOBJ {delobj}: asks again: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().entity_count(), before, "DELOBJ {delobj}");
        s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();

        // Mixed: the first one of this space that a cloud can be made of.
        s.input(Input::Pick(vec![elsewhere, line, here, second])).unwrap();
        s.input(Input::Keyword("No".into())).unwrap();
        assert!(!s.prompting(), "{}", s.prompt_text());
        let d = s.doc().unwrap();
        let cloud = d.space(&s.space()).unwrap().iter().last().unwrap().handle;
        assert_cloud(d, cloud, 5.0);
        assert!([elsewhere, line, second].iter().all(|h| d.entity(*h).is_some()), "DELOBJ {delobj}");
        assert_eq!(d.entity(here).is_some(), delobj == 0, "DELOBJ {delobj}");
    }
}

#[test]
fn a_saved_cloud_reads_back_as_a_cloud() {
    let mut s = Session::new();
    s.execute("revcloud", &json!({"p1": [0, 0], "p2": [100, 50], "arcLength": 15})).unwrap();
    let text = cadcraft_io::write_dxf(s.doc().unwrap());
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let appid = lines.windows(2).any(|w| w[0] == "0" && w[1] == "APPID")
        && lines.windows(4).any(|w| w[0] == "AcDbRegAppTableRecord" && w[1] == "2" && w[2] == "RevcloudProps");
    assert!(appid, "RevcloudProps is a registered application");
    let read = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let cloud = read.model.iter().find(|e| matches!(e.kind, EntityKind::LwPolyline(_))).map(|e| e.handle).unwrap();
    assert_cloud(&read, cloud, 15.0);
}

#[test]
fn a_cloud_skips_a_source_it_cannot_erase() {
    let mut s = Session::new();
    s.execute("setvar", &json!({"name": "DELOBJ", "value": 1})).unwrap();
    let line = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap()["handles"][0].as_str().and_then(Handle::parse_hex).unwrap();
    let locked = h(&s.execute("circle", &json!({"center": [20, 0], "radius": 5})).unwrap());
    let free = h(&s.execute("circle", &json!({"center": [40, 0], "radius": 5})).unwrap());
    s.execute("layer.new", &json!({"name": "KEEP"})).unwrap();
    s.execute("properties.set", &json!({"handles": [locked.hex()], "layer": "KEEP"})).unwrap();
    s.execute("layer.set", &json!({"name": "KEEP", "locked": true})).unwrap();

    s.cmdline("revcloud a 2 2 o").unwrap();
    s.input(Input::Pick(vec![line, locked, free])).unwrap();
    s.input(Input::Keyword("No".into())).unwrap();
    let d = s.doc().unwrap();
    assert!(d.entity(locked).is_some());
    assert!(d.entity(free).is_none());
    assert_cloud(d, last(&s), 2.0);

    // Recheck at the last question, when the layer may have been locked since the pick.
    s.execute("layer.set", &json!({"name": "KEEP", "locked": false})).unwrap();
    s.cmdline("revcloud o").unwrap();
    s.input(Input::Pick(vec![locked])).unwrap();
    s.execute("layer.set", &json!({"name": "KEEP", "locked": true})).unwrap();
    let before = s.doc().unwrap().entity_count();
    let _ = s.input(Input::Keyword("No".into()));
    assert!(s.prompt_text().contains("Select object"));
    s.cancel();
    assert!(s.execute("revcloud", &json!({"handle": locked.hex()})).is_err());
    assert_eq!(s.doc().unwrap().entity_count(), before);
    s.execute("setvar", &json!({"name": "DELOBJ", "value": 0})).unwrap();
    s.execute("revcloud", &json!({"handle": locked.hex()})).unwrap();
    assert!(s.doc().unwrap().entity(locked).is_some());
}
