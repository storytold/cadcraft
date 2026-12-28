//! Draw order (#439): DRAWORDER's Above objects / Under objects / Front / Back, typed and as JSON,
//! TEXTTOFRONT and HATCHTOBACK, and where a new hatch goes.

use cadcraft_engine::doc::color::Color;
use cadcraft_engine::doc::{Common, EntityKind, Handle, Image, Layer, Space};
use cadcraft_engine::geom::{Vec2, Vec3};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

/// A session with five lines; their handles in draw order.
fn five_lines() -> (Session, Vec<Handle>) {
    let mut s = Session::new();
    for y in 0..5 {
        s.execute("line", &json!({ "points": [[0, y], [10, y]] })).unwrap();
    }
    let hs = order(&s);
    (s, hs)
}

fn order(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().model.iter().map(|e| e.handle).collect()
}

fn hex(hs: &[Handle]) -> Vec<String> {
    hs.iter().map(|h| h.hex()).collect()
}

#[test]
fn draworder_json_keeps_relative_order() {
    let (mut s, h) = five_lines();
    // Front/back keep the moved objects' order among themselves, whatever order they are given in.
    s.execute("draworder", &json!({ "handles": hex(&[h[2], h[0]]), "order": "front" })).unwrap();
    assert_eq!(order(&s), [h[1], h[3], h[4], h[0], h[2]]);
    s.execute("draworder", &json!({ "handles": hex(&[h[2], h[0]]) })).unwrap();
    assert_eq!(order(&s), [h[0], h[2], h[1], h[3], h[4]], "back is the default");
    // Above: right over the topmost reference object.
    let r = s.execute("draworder", &json!({ "handles": hex(&[h[0], h[2]]), "order": "above", "reference": hex(&[h[1], h[3]]) })).unwrap();
    assert_eq!(r["moved"], 2);
    assert_eq!(order(&s), [h[1], h[3], h[0], h[2], h[4]]);
    // Under: right under the lowest reference object; a moved object among the references is skipped.
    s.execute("draworder.under", &json!({ "handles": hex(&[h[4]]), "reference": hex(&[h[3], h[0], h[4]]) })).unwrap();
    assert_eq!(order(&s), [h[1], h[4], h[3], h[0], h[2]]);
    s.execute("draworder.above", &json!({ "handles": hex(&[h[1]]), "reference": hex(&[h[2]]) })).unwrap();
    assert_eq!(order(&s), [h[4], h[3], h[0], h[2], h[1]]);
    // Bad options, missing references and unknown handles are refused without changes.
    let before = order(&s);
    assert!(s.execute("draworder", &json!({ "handles": hex(&[h[0]]), "order": "sideways" })).is_err());
    assert!(s.execute("draworder", &json!({ "handles": hex(&[h[0]]), "order": 3 })).is_err());
    assert!(s.execute("draworder", &json!({ "handles": hex(&[h[0]]), "order": "above" })).is_err());
    assert!(s.execute("draworder.above", &json!({ "handles": hex(&[h[0]]), "reference": "1A" })).is_err());
    assert!(s.execute("draworder.under", &json!({ "handles": hex(&[h[0]]), "reference": ["FFFFF"] })).is_err());
    assert!(s.execute("draworder.under", &json!({ "handles": hex(&[h[0]]), "reference": hex(&[h[0]]) })).is_err());
    assert_eq!(order(&s), before);
    // The old menu commands still work.
    s.execute("draworder.front", &json!({ "handles": hex(&[h[4]]) })).unwrap();
    assert_eq!(order(&s).last(), Some(&h[4]));
    s.execute("draworder.back", &json!({ "handles": hex(&[h[4]]) })).unwrap();
    assert_eq!(order(&s).first(), Some(&h[4]));
    assert!(s.running.is_none(), "JSON calls never prompt");
}

#[test]
fn draworder_typed_options_and_undo() {
    let (mut s, h) = five_lines();
    let undo = s.state().unwrap().undo.len();
    s.cmdline("draworder").unwrap();
    assert!(s.prompt_text().contains("Select objects"), "{}", s.prompt_text());
    s.input(Input::Pick(vec![h[0]])).unwrap();
    s.cmdline("").unwrap();
    assert!(s.prompt_text().contains("[Above objects/Under objects/Front/Back] <Back>"), "{}", s.prompt_text());
    s.cmdline("a").unwrap();
    assert!(s.prompt_text().contains("Select reference objects"), "{}", s.prompt_text());
    s.input(Input::Pick(vec![h[2]])).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(order(&s), [h[1], h[2], h[0], h[3], h[4]]);
    assert_eq!(s.state().unwrap().undo.len(), undo + 1, "one undo step");
    assert!(s.selection().is_empty(), "picked objects don't stay selected");
    // Enter takes the default, Back.
    s.cmdline("dr").unwrap();
    s.input(Input::Pick(vec![h[4]])).unwrap();
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(order(&s).first(), Some(&h[4]));
    // Front by keyword; with a pickfirst selection the option is asked at once.
    s.set_selection(vec![h[4]]);
    s.cmdline("draworder").unwrap();
    assert!(s.prompt_text().contains("ordering option"), "{}", s.prompt_text());
    s.cmdline("f").unwrap();
    assert_eq!(order(&s).last(), Some(&h[4]));
    // The Send Under Objects menu item goes from the objects straight to the references.
    s.start("draworder.under").unwrap();
    s.input(Input::Pick(vec![h[4]])).unwrap();
    s.cmdline("").unwrap();
    assert!(s.prompt_text().contains("Select reference objects"), "{}", s.prompt_text());
    s.input(Input::Pick(vec![h[1]])).unwrap();
    s.cmdline("").unwrap();
    assert_eq!(order(&s).first(), Some(&h[4]));
    // An empty reference set ends without changes.
    let before = order(&s);
    s.cmdline("draworder").unwrap();
    s.input(Input::Pick(vec![h[0]])).unwrap();
    s.cmdline("").unwrap();
    s.cmdline("u").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(order(&s), before);
    s.execute("u", &json!({})).unwrap();
    s.execute("u", &json!({})).unwrap();
    s.execute("u", &json!({})).unwrap();
    s.execute("u", &json!({})).unwrap();
    assert_eq!(order(&s), h, "undo restores the order");
}

#[test]
fn texttofront_and_hatchtoback() {
    let mut s = Session::new();
    s.execute("text", &json!({ "at": [0, 0], "height": 2, "text": "A" })).unwrap();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 5] })).unwrap();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [10, 10]] })).unwrap();
    let kinds = |s: &Session| s.doc().unwrap().model.iter().map(|e| e.kind.type_name()).collect::<Vec<_>>();
    // HATCH puts its hatch behind its boundary; move it to the front first.
    let hatch = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
    s.execute("draworder.front", &json!({ "handles": [hatch.hex()] })).unwrap();
    assert_eq!(kinds(&s).last(), Some(&"Hatch"));
    let r = s.execute("hatchtoback", &json!({})).unwrap();
    assert_eq!(r["moved"], 1);
    assert_eq!(kinds(&s).first(), Some(&"Hatch"));
    // Text only, then all annotation.
    let r = s.execute("texttofront", &json!({ "objects": "text" })).unwrap();
    assert_eq!(r["moved"], 1);
    assert_eq!(kinds(&s).last(), Some(&"Text"));
    s.execute("texttofront.dimensions", &json!({})).unwrap();
    assert!(kinds(&s).last().is_some_and(|k| k.contains("Dimension")), "{:?}", kinds(&s));
    assert!(s.execute("texttofront", &json!({ "objects": "everything" })).is_err());
    // Typed: the option prompt, Enter = All.
    s.cmdline("texttofront").unwrap();
    assert!(s.prompt_text().contains("[Text/Dimensions/Leaders/All] <All>"), "{}", s.prompt_text());
    s.cmdline("t").unwrap();
    assert!(s.running.is_none());
    assert_eq!(kinds(&s).last(), Some(&"Text"));
    assert!(s.log.iter().any(|l| l.contains("1 object(s) brought to front")), "{:?}", s.log);
    s.cmdline("texttofront").unwrap();
    s.cmdline("").unwrap();
    assert!(s.log.iter().any(|l| l.contains("2 object(s) brought to front")), "{:?}", s.log);
}

#[test]
fn texttofront_and_hatchtoback_across_all_spaces() {
    let mut s = Session::new();
    // In Model space: 1 line, 1 hatch, 1 text.
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap();
    s.execute("text", &json!({ "at": [0, 0], "height": 2, "text": "MText1" })).unwrap();

    // Create a paper space layout and switch to it.
    s.execute("layout.new", &json!({ "name": "Sheet1", "viewport": false })).unwrap();
    s.execute("layout.set", &json!({ "name": "Sheet1" })).unwrap();

    // In Sheet1 paper space: 1 line, 1 hatch, 1 text.
    s.execute("line", &json!({ "points": [[0, 0], [20, 0]] })).unwrap();
    s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
    s.execute("hatch", &json!({ "points": [[10, 10]], "pattern": "SOLID" })).unwrap();
    s.execute("text", &json!({ "at": [0, 0], "height": 3, "text": "PText1" })).unwrap();

    // Move hatches to the front in both spaces first.
    let m_hatch = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;
    let p_layout = s.doc().unwrap().layouts.iter().find(|l| l.name == "Sheet1").unwrap();
    let p_hatch = p_layout.entities.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap().handle;

    s.execute("layout.set", &json!({ "name": "Model" })).unwrap();
    s.execute("draworder.front", &json!({ "handles": [m_hatch.hex()] })).unwrap();
    s.execute("layout.set", &json!({ "name": "Sheet1" })).unwrap();
    s.execute("draworder.front", &json!({ "handles": [p_hatch.hex()] })).unwrap();

    // HATCHTOBACK acts across ALL spaces: model space AND layouts.
    let r = s.execute("hatchtoback", &json!({})).unwrap();
    assert_eq!(r["moved"], 2, "hatches sent to back in both model space and paper layout");

    let doc = s.doc().unwrap();
    let m_first = doc.model.iter().next().unwrap();
    assert!(matches!(m_first.kind, EntityKind::Hatch(_)), "model space hatch is back");
    let l_first = doc.layouts.iter().find(|l| l.name == "Sheet1").unwrap().entities.iter().next().unwrap();
    assert!(matches!(l_first.kind, EntityKind::Hatch(_)), "paper space hatch is back");

    // TEXTTOFRONT acts across ALL spaces: brings text in both model space and paper layout to front.
    let r = s.execute("texttofront", &json!({ "objects": "text" })).unwrap();
    assert_eq!(r["moved"], 2, "texts brought to front in both model space and paper layout");

    let doc = s.doc().unwrap();
    let m_last = doc.model.iter().last().unwrap();
    assert!(matches!(m_last.kind, EntityKind::Text(_)), "model space text is front");
    let l_last = doc.layouts.iter().find(|l| l.name == "Sheet1").unwrap().entities.iter().last().unwrap();
    assert!(matches!(l_last.kind, EntityKind::Text(_)), "paper space text is front");
}

/// A 100 x 100 image with its lower-left corner at (x, 0), added on top.
fn image(s: &mut Session, x: f64) -> Handle {
    let kind = EntityKind::Image(Image {
        insert: Vec3::new(x, 0.0, 0.0),
        u: Vec3::new(1.0, 0.0, 0.0),
        v: Vec3::new(0.0, 1.0, 0.0),
        size: Vec2::new(100.0, 100.0),
        path: "aerial.png".into(),
        name: "aerial".into(),
        ..Image::default()
    });
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), kind).unwrap()
}

/// Run a command that makes objects; their handles.
fn made(s: &mut Session, cmd: &str, p: Value) -> Vec<Handle> {
    let r = s.execute(cmd, &p).unwrap();
    let one = |v: &Value| Handle::parse_hex(v.as_str().unwrap()).unwrap();
    r["handles"].as_array().map_or_else(|| vec![one(&r["handle"])], |hs| hs.iter().map(one).collect())
}

fn rect(s: &mut Session, a: [i32; 2], b: [i32; 2]) -> Handle {
    made(s, "rectang", json!({ "p1": a, "p2": b }))[0]
}

#[test]
fn a_new_hatch_goes_between_its_boundary_and_the_image_under_it() {
    for (cmd, by_point, associative) in [("hatch", true, true), ("hatch", false, true), ("hatch", true, false), ("gradient", false, true)] {
        let mut s = Session::new();
        let img = image(&mut s, 0.0);
        let boundary = rect(&mut s, [10, 10], [40, 40]);
        let over = made(&mut s, "line", json!({ "points": [[60, 60], [70, 70]] }))[0];
        let mut p = if by_point { json!({ "points": [[20, 20]] }) } else { json!({ "handles": [boundary.hex()] }) };
        p["associative"] = json!(associative);
        let hatch = made(&mut s, cmd, p)[0];
        assert_eq!(order(&s), [img, hatch, boundary, over], "{cmd}, by point: {by_point}, associative: {associative}");
        // The place is kept in the file.
        let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
        assert_eq!(back.model.handles(), order(&s), "after a save");
    }
}

#[test]
fn a_new_hatch_goes_over_the_image_under_the_lowest_of_its_boundary_objects() {
    // The lowest is one of the outer lines, or the island.
    for island_first in [false, true] {
        let mut s = Session::new();
        let img = image(&mut s, 0.0);
        let island = |s: &mut Session| made(s, "circle", json!({ "center": [25, 25], "radius": 5 }))[0];
        let mut boundary = Vec::new();
        if island_first {
            boundary.push(island(&mut s));
        }
        for [a, b] in [[[10, 10], [40, 10]], [[40, 10], [40, 40]], [[40, 40], [10, 40]], [[10, 40], [10, 10]]] {
            boundary.extend(made(&mut s, "line", json!({ "points": [a, b] })));
        }
        if !island_first {
            boundary.push(island(&mut s));
        }
        let hatch = made(&mut s, "hatch", json!({ "points": [[12, 12]] }))[0];
        let mut want = vec![img, hatch];
        want.extend(&boundary);
        assert_eq!(order(&s), want, "island first: {island_first}");
    }
    // Separate hatches: each by what lies under its own boundary.
    let mut s = Session::new();
    let a = rect(&mut s, [10, 10], [20, 20]);
    let img = image(&mut s, 0.0);
    let b = rect(&mut s, [30, 30], [40, 40]);
    let h = made(&mut s, "hatch", json!({ "handles": hex(&[b, a]), "separate": true }));
    assert_eq!(order(&s), [h[1], a, img, h[0], b]);
}

#[test]
fn a_new_hatch_stays_over_an_image_whose_frame_closes_its_boundary() {
    let mut s = Session::new();
    let below = made(&mut s, "line", json!({ "points": [[200, 0], [210, 0]] }))[0];
    let img = image(&mut s, 0.0);
    // Reaches past the image's right edge: a pick on the image is bounded by both.
    let boundary = rect(&mut s, [80, 10], [120, 40]);
    let hatch = made(&mut s, "hatch", json!({ "points": [[90, 20]] }))[0];
    assert_eq!(order(&s), [below, img, hatch, boundary]);
    let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch).unwrap().kind else { panic!("not a hatch") };
    assert!(h.loops[0].sources.contains(&img) && h.loops[0].sources.contains(&boundary), "{:?}", h.loops[0].sources);
    // Only the frame: directly over the image.
    let other = image(&mut s, 300.0);
    let label = made(&mut s, "text", json!({ "at": [320, 20], "height": 2, "text": "A" }));
    let hatch2 = made(&mut s, "hatch", json!({ "points": [[350, 50]] }))[0];
    let last = *order(&s).last().unwrap();
    assert_eq!(order(&s), [below, img, hatch, boundary, other, hatch2, last]);
    assert_eq!(label, [last]);
}

/// A wipeout masks what is under it, so a hatch picked in its frame goes over it.
#[test]
fn a_new_hatch_stays_over_a_wipeout_whose_frame_closes_its_boundary() {
    for crossed in [false, true] {
        let mut s = Session::new();
        let wipeout = made(&mut s, "wipeout", json!({ "points": [[0, 0], [100, 0], [100, 100], [0, 100]] }))[0];
        // Drawn later, over the wipeout's right side: a pick in the overlap is bounded by both.
        let boundary = crossed.then(|| rect(&mut s, [80, 10], [120, 40]));
        let hatch = made(&mut s, "hatch", json!({ "points": [[90, 20]], "pattern": "SOLID" }))[0];
        let mut want = vec![wipeout, hatch];
        want.extend(boundary);
        assert_eq!(order(&s), want, "crossed: {crossed}");
        let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch).unwrap().kind else { panic!("not a hatch") };
        assert!(h.loops[0].sources.contains(&wipeout), "{:?}", h.loops[0].sources);
    }
}

/// A text drawn before the outline stays over the hatch, also where the hatch goes over a backdrop.
#[test]
fn a_new_hatch_hides_no_label_drawn_before_its_boundary() {
    let label = |s: &mut Session| made(s, "text", json!({ "at": [20, 25], "height": 5, "text": "R1" }))[0];
    let solid = |s: &mut Session, p: [i32; 2]| made(s, "hatch", json!({ "points": [p], "pattern": "SOLID" }))[0];
    // Nothing under it: at the back.
    let mut s = Session::new();
    let text = label(&mut s);
    let boundary = rect(&mut s, [10, 10], [40, 40]);
    let hatch = solid(&mut s, [12, 12]);
    assert_eq!(order(&s), [hatch, text, boundary]);
    // Over an image.
    let mut s = Session::new();
    let img = image(&mut s, 0.0);
    let text = label(&mut s);
    let boundary = rect(&mut s, [10, 10], [40, 40]);
    let hatch = solid(&mut s, [12, 12]);
    assert_eq!(order(&s), [img, hatch, text, boundary]);
    // Over a solid fill; a round boundary reaches it with its arc only.
    let mut s = Session::new();
    let outer = rect(&mut s, [0, 0], [100, 18]);
    let fill = solid(&mut s, [2, 2]);
    let text = label(&mut s);
    let round = made(&mut s, "circle", json!({ "center": [25, 25], "radius": 12 }))[0];
    let hatch = made(&mut s, "hatch", json!({ "handles": [round.hex()], "pattern": "SOLID" }))[0];
    assert_eq!(order(&s), [fill, hatch, outer, text, round]);
    // An image beside the boundary, or touching it, is not under the hatch.
    for x in [40.0, 200.0] {
        let mut s = Session::new();
        let text = label(&mut s);
        let img = image(&mut s, x);
        let boundary = rect(&mut s, [10, 10], [40, 40]);
        let hatch = made(&mut s, "hatch", json!({ "handles": [boundary.hex()], "pattern": "SOLID" }))[0];
        assert_eq!(order(&s), [hatch, text, img, boundary], "image at {x}");
    }
}

/// What is not displayed is not under the hatch: a label that shows now stays visible.
#[test]
fn a_new_hatch_hides_no_label_over_a_backdrop_that_is_not_displayed() {
    for how in ["off", "frozen", "hidden"] {
        let mut s = Session::new();
        let text = made(&mut s, "text", json!({ "at": [20, 25], "height": 5, "text": "R1" }))[0];
        let img = image(&mut s, 0.0);
        let boundary = rect(&mut s, [10, 10], [40, 40]);
        let d = s.doc_mut().unwrap();
        if how == "hidden" {
            d.hidden_objects.insert(img);
        } else {
            d.layers.push(Layer { name: "IMG".into(), on: how != "off", frozen: how == "frozen", ..Layer::default() });
            d.modify_entity(img, |e| e.common.layer = "IMG".into()).unwrap();
        }
        let hatch = made(&mut s, "hatch", json!({ "handles": [boundary.hex()], "pattern": "SOLID" }))[0];
        assert_eq!(order(&s), [hatch, text, img, boundary], "{how}");
    }
}

/// A backdrop where the hatch is empty (in an island, or beside a round outline) is not under it.
#[test]
fn a_new_hatch_hides_no_label_over_a_backdrop_outside_its_fill() {
    // The island is larger than the image, or its frame.
    for island in [[[-5, -5], [105, 105]], [[0, 0], [100, 100]]] {
        // (island style, the hatch fills the image's place)
        for (style, filled) in [("normal", false), ("outer", false), ("ignore", true)] {
            let mut s = Session::new();
            let text = made(&mut s, "text", json!({ "at": [150, 20], "height": 5, "text": "R1" }))[0];
            let img = image(&mut s, 0.0);
            let inner = rect(&mut s, island[0], island[1]);
            let outer = rect(&mut s, [-20, -20], [200, 200]);
            let hatch = made(&mut s, "hatch", json!({ "handles": hex(&[inner, outer]), "pattern": "SOLID", "style": style }))[0];
            let want = if filled { [text, img, hatch, inner, outer] } else { [hatch, text, img, inner, outer] };
            assert_eq!(order(&s), want, "{style}, island {island:?}");
        }
    }
    // An island in the island is filled again, and the image reaches under it.
    let mut s = Session::new();
    let img = image(&mut s, 0.0);
    let rects = [[[40, 40], [60, 60]], [[-5, -5], [105, 105]], [[-20, -20], [200, 200]]].map(|[a, b]| rect(&mut s, a, b));
    let hatch = made(&mut s, "hatch", json!({ "handles": hex(&rects), "pattern": "SOLID", "style": "normal" }))[0];
    assert_eq!(order(&s), [img, hatch, rects[0], rects[1], rects[2]]);
    // The image is in the corner of the circle's box, or reaches into the circle.
    for (radius, reaches) in [(110, false), (150, true)] {
        let mut s = Session::new();
        let text = made(&mut s, "text", json!({ "at": [180, 180], "height": 5, "text": "R1" }))[0];
        let img = image(&mut s, 0.0);
        let round = made(&mut s, "circle", json!({ "center": [180, 180], "radius": radius }))[0];
        let hatch = made(&mut s, "hatch", json!({ "handles": [round.hex()], "pattern": "SOLID" }))[0];
        let want = if reaches { [text, img, hatch, round] } else { [hatch, text, img, round] };
        assert_eq!(order(&s), want, "radius {radius}");
    }
}

/// The active viewport hides an image on a layer it freezes; another viewport shows it.
#[test]
fn a_new_hatch_made_in_a_viewport_passes_over_an_image_it_freezes() {
    for freezes in [true, false] {
        let mut s = Session::new();
        let text = made(&mut s, "text", json!({ "at": [20, 25], "height": 5, "text": "R1" }))[0];
        let img = image(&mut s, 0.0);
        let boundary = rect(&mut s, [10, 10], [40, 40]);
        s.execute("layer.new", &json!({ "name": "IMG" })).unwrap();
        s.execute("properties.set", &json!({ "handles": [img.hex()], "layer": "IMG" })).unwrap();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        let r = s.execute("mview", &json!({ "count": 2, "p1": [20, 20], "p2": [220, 120] })).unwrap();
        s.execute("vplayer", &json!({ "handles": [r["viewports"][0]], "freeze": ["IMG"] })).unwrap();
        s.execute("mspace", &json!({ "handle": r["viewports"][usize::from(!freezes)] })).unwrap();
        let hatch = made(&mut s, "hatch", json!({ "handles": [boundary.hex()], "pattern": "SOLID" }))[0];
        let want = if freezes { [hatch, text, img, boundary] } else { [text, img, hatch, boundary] };
        assert_eq!(order(&s), want, "freezes: {freezes}");
    }
}

/// A small circle stays round beside a distant outline of the same hatch: the image under its top is found.
#[test]
fn a_new_hatch_of_a_small_and_a_distant_outline_goes_over_the_image_under_the_small_one() {
    let mut s = Session::new();
    let img = image(&mut s, 0.0);
    let round = made(&mut s, "circle", json!({ "center": [50, -5], "radius": 10 }))[0];
    let far = rect(&mut s, [200_000, 0], [200_100, 100]);
    let hatch = made(&mut s, "hatch", json!({ "handles": hex(&[round, far]), "pattern": "SOLID" }))[0];
    assert_eq!(order(&s), [img, hatch, round, far]);
}

/// A long, thin outline reaches over an image by its small height only.
#[test]
fn a_new_hatch_in_a_long_thin_outline_goes_over_the_image_under_it() {
    let mut s = Session::new();
    let img = image(&mut s, 0.0);
    let boundary = rect(&mut s, [0, 0], [2_000_000, 1]);
    let hatch = made(&mut s, "hatch", json!({ "handles": [boundary.hex()], "pattern": "SOLID" }))[0];
    assert_eq!(order(&s), [img, hatch, boundary]);
}

/// A pattern with a background colour is filled, so it would hide a hatch under it.
#[test]
fn a_new_hatch_goes_over_a_pattern_with_a_background() {
    let mut s = Session::new();
    let outer = rect(&mut s, [0, 0], [100, 100]);
    let below = made(&mut s, "hatch", json!({ "handles": [outer.hex()], "pattern": "ANSI31" }))[0];
    let boundary = rect(&mut s, [10, 10], [40, 40]);
    let new = |s: &mut Session| made(s, "hatch", json!({ "handles": [boundary.hex()], "pattern": "SOLID" }))[0];
    let first = new(&mut s);
    assert_eq!(order(&s), [first, below, outer, boundary]);
    s.doc_mut()
        .unwrap()
        .modify_entity(below, |e| {
            if let EntityKind::Hatch(h) = &mut e.kind {
                h.background = Some(Color::Index(2));
            }
        })
        .unwrap();
    let second = new(&mut s);
    assert_eq!(order(&s), [first, below, second, outer, boundary]);
}

/// An edge two outlines share cancels under odd parity: the image over it is over no filled area,
/// unless it reaches the part that is filled.
#[test]
fn a_new_hatch_hides_no_label_over_an_image_on_an_edge_that_cancels() {
    // The second triangle lies in the first, and their long sides share the diagonal; the fill is
    // the first triangle without the second, which is left of x = 50.
    for (x, filled) in [(110.0, false), (0.0, true)] {
        let mut s = Session::new();
        let text = made(&mut s, "text", json!({ "at": [1, 5], "height": 2, "text": "R1" }))[0];
        let img = image(&mut s, x);
        let a = made(&mut s, "pline", json!({ "points": [[0, 0], [200, 0], [0, 200]], "closed": true }))[0];
        let b = made(&mut s, "pline", json!({ "points": [[50, 0], [200, 0], [50, 150]], "closed": true }))[0];
        let hatch = made(&mut s, "hatch", json!({ "handles": hex(&[a, b]), "pattern": "SOLID" }))[0];
        let want = if filled { [text, img, hatch, a, b] } else { [hatch, text, img, a, b] };
        assert_eq!(order(&s), want, "image at {x}");
    }
}

/// An edge shared with another loop in part borders fill along the rest of it; and fill that is
/// narrower than the distance a sample is taken at is still found.
#[test]
fn a_new_hatch_goes_over_an_image_on_fill_beside_an_edge_that_is_shared_in_part() {
    // Only the middle square (45, 45) to (55, 55) is filled, over the image; each of its sides is part
    // of a longer side of a pinwheel rectangle, shared with the next at its middle.
    let mut s = Session::new();
    let img = image(&mut s, -20.0);
    let rects = [[[0, 0], [100, 100]], [[0, 0], [55, 45]], [[55, 0], [100, 55]], [[45, 55], [100, 100]], [[0, 45], [45, 100]]]
        .map(|[a, b]| rect(&mut s, a, b));
    let hatch = made(&mut s, "hatch", json!({ "handles": hex(&rects), "pattern": "SOLID", "style": "normal" }))[0];
    let mut want = vec![img, hatch];
    want.extend(rects);
    assert_eq!(order(&s), want);
    // A strip of 0.001 between two triangles crosses the image.
    let mut s = Session::new();
    let text = made(&mut s, "text", json!({ "at": [1, 5], "height": 2, "text": "R1" }))[0];
    let img = image(&mut s, 19950.0);
    let a = made(&mut s, "pline", json!({ "points": [[0, 0], [20000, 0], [0, 20000]], "closed": true }))[0];
    let b = made(&mut s, "pline", json!({ "points": [[0.001, 0.001], [19999.998, 0.001], [0.001, 19999.998]], "closed": true }))[0];
    let hatch = made(&mut s, "hatch", json!({ "handles": hex(&[a, b]), "pattern": "SOLID" }))[0];
    assert_eq!(order(&s), [text, img, hatch, a, b]);
}

#[test]
fn hatchedit_separate_keeps_the_new_hatches_over_the_image() {
    let mut s = Session::new();
    let img = image(&mut s, 0.0);
    let a = rect(&mut s, [10, 10], [20, 20]);
    let b = rect(&mut s, [30, 30], [40, 40]);
    let hatch = made(&mut s, "hatch", json!({ "handles": hex(&[a, b]) }))[0];
    let new = made(&mut s, "hatchedit", json!({ "handles": [hatch.hex()], "separate": true }))[0];
    assert_eq!(order(&s), [img, new, hatch, a, b]);
}
