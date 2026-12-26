//! IMAGEADJUST: brightness, contrast and fade from JSON, from the prompts and from
//! `properties.set`, on several images at once, on locked layers, and as one undo step.

use cadcraft_engine::doc::{Common, EntityKind, Handle, Image};
use cadcraft_engine::properties::describe;
use cadcraft_engine::{ImageSettings, Input, Session};
use serde_json::json;

fn add(s: &mut Session, brightness: u8, fade: u8, layer: &str) -> Handle {
    let i = Image { path: "a.png".into(), name: "a".into(), brightness, fade, ..Image::default() };
    let d = s.doc_mut().unwrap();
    d.ensure_layer(layer);
    d.add(&cadcraft_engine::doc::Space::Model, Common { layer: layer.into(), ..Common::default() }, EntityKind::Image(i)).unwrap()
}

/// (brightness, contrast, fade) of image `h`.
fn of(s: &Session, h: Handle) -> (u8, u8, u8) {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Image(i) => (i.brightness, i.contrast, i.fade),
        k => panic!("{}", k.type_name()),
    }
}

#[test]
fn json_sets_reports_and_resets() {
    let mut s = Session::new();
    let h = add(&mut s, 50, 0, "0");
    let r = s.execute("imageadjust", &json!({ "handles": [h.hex()], "fade": 60, "brightness": 70 })).unwrap();
    assert_eq!((r["changed"].as_u64(), of(&s, h)), (Some(1), (70, 50, 60)), "contrast stays: {r}");
    // No value: a report, and no undo step.
    let r = s.execute("imageadjust", &json!({ "handles": [h.hex()] })).unwrap();
    assert_eq!((r["changed"].as_u64(), r["images"][0]["fade"].as_u64(), r["images"][0]["name"].as_str()), (Some(0), Some(60), Some("a")));
    s.execute("imageadjust", &json!({ "handles": [h.hex()], "reset": true, "contrast": 10 })).unwrap();
    assert_eq!(of(&s, h), (50, 10, 0));
    // The report took none, so one undo is the reset.
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(of(&s, h), (70, 50, 60));
}

#[test]
fn bad_values_and_selections_change_nothing() {
    let mut s = Session::new();
    let h = add(&mut s, 50, 0, "0");
    for p in [
        json!({ "fade": 101 }),
        json!({ "fade": -1 }),
        json!({ "contrast": "high" }),
        json!({ "brightness": 60, "fade": 200 }),
        json!({ "reset": 1 }),
    ] {
        let mut p = p;
        p["handles"] = json!([h.hex()]);
        assert!(s.execute("imageadjust", &p).is_err(), "{p}");
    }
    assert_eq!(of(&s, h), (50, 50, 0));
    let line = s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap()["handles"][0].clone();
    assert!(s.execute("imageadjust", &json!({ "handles": [line], "fade": 10 })).is_err(), "not an image");
}

#[test]
fn images_on_locked_layers_are_left_alone_and_said_so() {
    let mut s = Session::new();
    let (free, locked) = (add(&mut s, 50, 0, "0"), add(&mut s, 50, 0, "Scan"));
    s.execute("layer.set", &json!({ "name": "Scan", "locked": true })).unwrap();
    let r = s.execute("imageadjust", &json!({ "handles": [free.hex(), locked.hex()], "fade": 40 })).unwrap();
    assert_eq!((of(&s, free).2, of(&s, locked).2), (40, 0));
    assert_eq!((r["changed"].as_u64(), r["locked"].as_u64()), (Some(1), Some(1)));
    assert!(r["message"].as_str().is_some_and(|m| m.contains("locked layer")), "{r}");
}

/// Typed: images are asked for, values can be set in any number and order, and nothing changes
/// until Enter; a value not typed stays each image's own.
#[test]
fn the_prompts_set_values_and_enter_keeps_them() {
    let mut s = Session::new();
    let (a, b) = (add(&mut s, 30, 0, "0"), add(&mut s, 80, 10, "0"));
    let line = s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap()["handles"][0].as_str().and_then(Handle::parse_hex).unwrap();
    s.start("imageadjust").unwrap();
    // A selection without an image asks again.
    for i in [Input::Pick(vec![line]), Input::Enter] {
        s.input(i).unwrap();
    }
    assert!(s.current_prompt().unwrap().accept.select);
    // One at a time, as clicks give them.
    for i in [Input::Pick(vec![a]), Input::Pick(vec![b]), Input::Enter] {
        s.input(i).unwrap();
    }
    for t in ["F", "45", "C", "200", "20"] {
        let _ = s.cmdline(t);
    }
    assert_eq!((of(&s, a), of(&s, b)), ((30, 50, 0), (80, 50, 10)), "not kept yet");
    let live = s.image_adjust().unwrap();
    assert_eq!((live.shared.brightness, live.set), (None, ImageSettings { brightness: None, contrast: Some(20), fade: Some(45) }), "200 is refused");
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!((of(&s, a), of(&s, b)), ((30, 20, 45), (80, 20, 45)));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!((of(&s, a), of(&s, b)), ((30, 50, 0), (80, 50, 10)), "one undo step");
}

#[test]
fn esc_leaves_the_images_as_they_were() {
    let mut s = Session::new();
    let h = add(&mut s, 50, 0, "0");
    s.set_selection(vec![h]);
    s.start("imageadjust").unwrap();
    s.set_image_adjust(ImageSettings { fade: Some(90), ..ImageSettings::default() });
    s.cancel();
    assert_eq!((of(&s, h), s.image_adjust()), ((50, 50, 0), None));
}

/// An image whose layer was locked after it was picked stays as it was, and the command says so.
#[test]
fn an_image_locked_meanwhile_is_reported() {
    let mut s = Session::new();
    s.execute("layer.new", &json!({ "name": "L" })).unwrap();
    let (a, b) = (add(&mut s, 50, 0, "0"), add(&mut s, 50, 0, "L"));
    s.set_selection(vec![a, b]);
    s.start("imageadjust").unwrap();
    s.set_image_adjust(ImageSettings { fade: Some(40), ..ImageSettings::default() });
    s.execute("layer.set", &json!({ "name": "L", "locked": true })).unwrap();
    let before = s.log_mark();
    s.cmdline("").unwrap();
    assert_eq!((of(&s, a), of(&s, b)), ((50, 50, 40), (50, 50, 0)));
    assert!(s.log_since(before).iter().any(|l| l.contains("locked layer")), "{:?}", s.log_since(before));
}

/// OK in the window ends the command even while its command line waits for a value.
#[test]
fn a_commit_ends_the_command_at_any_prompt() {
    let mut s = Session::new();
    let h = add(&mut s, 50, 0, "0");
    s.set_selection(vec![h]);
    s.start("imageadjust").unwrap();
    s.cmdline("Brightness").unwrap();
    s.set_image_adjust(ImageSettings { brightness: Some(65), ..ImageSettings::default() });
    assert!(s.commit_image_adjust().unwrap());
    assert_eq!((of(&s, h), s.running.is_none()), ((65, 50, 0), true));
}

/// The Properties palette's rows: described for one or many images and set by the same keys.
#[test]
fn properties_describe_and_set_the_settings() {
    let mut s = Session::new();
    let (a, b) = (add(&mut s, 30, 5, "0"), add(&mut s, 80, 5, "0"));
    let rows = |s: &Session| describe(s.doc().unwrap(), &[a, b], None).groups.into_iter().find(|g| g.name == "Image").unwrap().rows;
    let r = rows(&s);
    assert_eq!(
        r.iter().map(|r| (r.key, r.varies, r.display.as_str())).collect::<Vec<_>>(),
        [("brightness", true, "*VARIES*"), ("contrast", false, "50"), ("fade", false, "5")]
    );
    let hs = json!([a.hex(), b.hex()]);
    s.execute("properties.set", &json!({ "handles": hs, "brightness": 60 })).unwrap();
    assert!(!rows(&s)[0].varies);
    let r = s.execute("properties.set", &json!({ "handles": hs, "fade": 300 })).unwrap();
    assert_eq!((r["ignored"].clone(), of(&s, a)), (json!(["fade"]), (60, 50, 5)));
}
