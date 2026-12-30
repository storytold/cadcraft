//! TOLERANCE (#420): feature control frames from the JSON form and the command line, edited by
//! MOVE / ROTATE / MIRROR, exploded into plain geometry and text, hostile input refused.

use cadcraft_engine::doc::color::Color;
use cadcraft_engine::doc::{EntityKind, GdtPrim, Space, Tolerance};
use cadcraft_engine::geom::{Bounds2, Vec2, Vec3};
use cadcraft_engine::{Session, render, select};
use serde_json::json;

fn tolerance(s: &Session) -> (String, Tolerance) {
    let d = s.doc().unwrap();
    d.model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Tolerance(t) => Some((e.handle.hex(), t.clone())),
            _ => None,
        })
        .expect("a tolerance")
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9
}

#[test]
fn json_form_composes_the_frame() {
    let mut s = Session::new();
    let r = s
        .execute(
            "tolerance",
            &json!({
                "at": [10, 20],
                "symbol": "position",
                "tol1": "%%c0.1(M)",
                "datums": ["A", "B(L)", { "letter": "C", "material": "S" }],
                "line2": { "symbol": "flatness", "tol1": { "value": 0.02 } },
                "height": "2.5",
                "projected": true,
                "datumId": "D",
                "rotation": 90
            }),
        )
        .unwrap();
    let want = "{\\Fgdt;j}%%v{\\Fgdt;n}0.1{\\Fgdt;m}%%v%%vA%%vB{\\Fgdt;l}%%vC{\\Fgdt;s}^J{\\Fgdt;c}%%v0.02^J2.5{\\Fgdt;p}^JD";
    assert_eq!(r["text"], want);
    let (h, t) = tolerance(&s);
    assert_eq!(r["handle"], h);
    assert_eq!(t.text, want);
    assert_eq!(t.style, "Standard");
    assert!(near(t.insert, Vec3::new(10.0, 20.0, 0.0)) && near(t.dir, Vec3::new(0.0, 1.0, 0.0)), "{t:?}");
}

#[test]
fn command_line_prompts() {
    let mut s = Session::new();
    // Characteristic, two tolerance values (the second skipped), datums until an empty input,
    // then the location.
    s.script("TOLERANCE\nposition\n%%c0.1(M)\n\nA\nB(M)\n\n5,5\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let (_, t) = tolerance(&s);
    assert_eq!(t.text, "{\\Fgdt;j}%%v{\\Fgdt;n}0.1{\\Fgdt;m}%%v%%vA%%vB{\\Fgdt;m}");
    assert!(near(t.insert, Vec3::new(5.0, 5.0, 0.0)));

    // One line with keyword shortcuts; "none" skips a value, the third datum ends the prompts.
    let mut s = Session::new();
    s.cmdline("tol F 0.05 none A B C 1,2").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let (_, t) = tolerance(&s);
    assert_eq!(t.text, "{\\Fgdt;c}%%v0.05%%v%%vA%%vB%%vC");
    assert!(near(t.insert, Vec3::new(1.0, 2.0, 0.0)));
}

#[test]
fn command_line_rejects_bad_symbols_and_empty_frames() {
    let mut s = Session::new();
    s.cmdline("tolerance").unwrap();
    s.cmdline("mmc").unwrap();
    // A material condition is no characteristic: the prompt repeats.
    assert!(s.prompt_text().contains("geometric characteristic"), "{}", s.prompt_text());
    s.script("None\n\n\n\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(s.doc().unwrap().model.iter().all(|e| !matches!(e.kind, EntityKind::Tolerance(_))));
}

#[test]
fn transforms_and_grips() {
    let mut s = Session::new();
    s.execute("tolerance", &json!({ "at": [1, 1], "symbol": "flatness", "tol1": "0.1" })).unwrap();
    let (h, t0) = tolerance(&s);
    assert_eq!(EntityKind::Tolerance(t0.clone()).grips().len(), 1);
    s.execute("move", &json!({ "handles": [h], "delta": [2, 3] })).unwrap();
    assert!(near(tolerance(&s).1.insert, Vec3::new(3.0, 4.0, 0.0)));
    s.execute("rotate", &json!({ "handles": [h], "base": [0, 0], "angle": 90 })).unwrap();
    let t = tolerance(&s).1;
    assert!(near(t.insert, Vec3::new(-4.0, 3.0, 0.0)) && near(t.dir, Vec3::new(0.0, 1.0, 0.0)), "{t:?}");
    // Mirrored frames keep reading the same way (like text with MIRRTEXT 0).
    s.execute("mirror", &json!({ "handles": [h], "p1": [0, 0], "p2": [0, 1], "erase": true })).unwrap();
    let t = tolerance(&s).1;
    assert!(near(t.insert, Vec3::new(4.0, 3.0, 0.0)) && near(t.dir, Vec3::new(0.0, 1.0, 0.0)), "{t:?}");
    assert_eq!(t.text, t0.text);
}

#[test]
fn explode_gives_lines_symbols_and_text() {
    let mut s = Session::new();
    s.execute("tolerance", &json!({ "at": [0, 0], "symbol": "position", "tol1": "%%c0.1(M)", "datums": ["A"] })).unwrap();
    let (h, _) = tolerance(&s);
    let r = s.execute("explode", &json!({ "handles": [h] })).unwrap();
    assert!(r["handles"].as_array().unwrap().len() > 8, "{r}");
    let d = s.doc().unwrap();
    let kinds: Vec<&EntityKind> = d.model.iter().map(|e| &e.kind).collect();
    assert!(!kinds.iter().any(|k| matches!(k, EntityKind::Tolerance(_))));
    let texts: Vec<&str> = kinds
        .iter()
        .filter_map(|k| match k {
            EntityKind::Text(t) => Some(t.value.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["0.1", "A"]);
    // Position and diameter symbols and the circled M: circles; the boxes: lines.
    assert_eq!(kinds.iter().filter(|k| matches!(k, EntityKind::Circle(_))).count(), 3);
    assert!(kinds.iter().filter(|k| matches!(k, EntityKind::Line(_))).count() >= 6);
}

#[test]
fn hostile_params_are_refused_without_panicking() {
    let mut s = Session::new();
    for p in [
        json!({ "at": [0, 0] }),
        json!({ "at": [0, 0], "symbol": "nonsense" }),
        json!({ "at": [0, 0], "symbol": "mmc" }),
        json!({ "symbol": "position" }),
        json!({ "at": [0, 0], "symbol": "position", "style": "NoSuchStyle" }),
        json!({ "at": [0, 0], "text": "" }),
    ] {
        assert!(s.execute("tolerance", &p).is_err(), "{p}");
    }
    let huge = "{\\Fgdt;j}%%v".repeat(100_000);
    for p in [
        json!({ "at": [0, 0], "text": "{\\Fgdt;" }),
        json!({ "at": [0, 0], "text": "x{\\Fgdt;j" }),
        json!({ "at": [0, 0], "text": huge }),
        json!({ "at": [0, 0], "symbol": "position", "tol1": "x".repeat(100_000), "datums": [1, null, {}, "A"], "rotation": 1e308 }),
        json!({ "at": [1e308, -1e308], "tol1": { "value": "%%v^J{}\\" }, "height": 1e300 }),
    ] {
        if s.execute("tolerance", &p).is_ok() {
            let t = tolerance(&s).1;
            assert!(t.text.chars().count() <= cadcraft_engine::doc::MAX_FRAME_CHARS);
            let _ = s.execute("explode", &json!({ "handles": [tolerance(&s).0] }));
        }
    }
}

/// A drawing with one frame placed by `p` over the default ones, with the text style's width factor.
fn framed(width_factor: f64, p: serde_json::Value) -> Session {
    let mut s = Session::new();
    for st in &mut *s.doc_mut().unwrap().text_styles {
        st.width_factor = width_factor;
    }
    let mut params = json!({ "at": [0, 0], "symbol": "position", "tol1": "0.1" });
    params.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
    s.execute("tolerance", &params).unwrap();
    s
}

/// The upright box around the frame as it is drawn.
fn drawn(s: &Session) -> Bounds2 {
    let d = s.doc().unwrap();
    let list = render::build_entities(d, d.model.iter().map(|e| &**e), &render::Options::default());
    Bounds2::from_points(list.prims.iter().flat_map(|p| list.points(p).iter().copied()))
}

fn fenced(s: &Session, a: (f64, f64), b: (f64, f64)) -> bool {
    let d = s.doc().unwrap();
    !select::select_fence(d, &Space::Model, &[Vec2::new(a.0, a.1), Vec2::new(b.0, b.1)]).is_empty()
}

fn clicked(s: &Session, x: f64, y: f64) -> bool {
    select::pick(s.doc().unwrap(), &Space::Model, Vec2::new(x, y), 0.01).is_some()
}

/// A fence, a click and a window take a frame where it is drawn, whatever its text style's width
/// factor and however wide its letters are (#4095).
#[test]
fn a_frame_is_selected_where_it_is_drawn() {
    for (width_factor, tol1) in [(1.0, "0.1"), (2.0, "0.1"), (0.5, "0.1"), (1.0, "MMMMMM"), (1.0, "iiiiii")] {
        let s = framed(width_factor, json!({ "tol1": tol1 }));
        let (case, b) = (format!("factor {width_factor}, {tol1}"), drawn(&s));
        let (x, y) = (b.max.x, b.center().y);
        assert!(fenced(&s, (x, y - 1.0), (x, y + 1.0)), "{case}: along the right side");
        assert!(fenced(&s, (x - 0.02, y - 1.0), (x - 0.02, y + 1.0)), "{case}: across it");
        assert!(!fenced(&s, (x + 0.02, y), (x + 1.0, y)), "{case}: beside it");
        assert!(clicked(&s, x - 0.05, y) && !clicked(&s, x + 0.05, y), "{case}: a click");
        let window = |right: f64| {
            select::select_window(s.doc().unwrap(), &Space::Model, Bounds2::new(b.min - Vec2::new(0.1, 0.1), Vec2::new(right, b.max.y + 0.1)), false)
        };
        assert_eq!((window(x + 0.01).len(), window(x - 0.01).len()), (1, 0), "{case}: a window");
    }
}

/// The empty corners of the upright box around a turned frame, and the room beside a line shorter
/// than the next, are not the frame.
#[test]
fn a_frame_is_not_selected_beside_its_lines() {
    let s = framed(1.0, json!({ "rotation": 45, "datums": ["A", "B"] }));
    let b = drawn(&s);
    let (mid, corner) = (b.center(), Vec2::new(b.max.x, b.min.y));
    assert!(clicked(&s, mid.x, mid.y));
    assert!(!clicked(&s, corner.x, corner.y) && !fenced(&s, (corner.x - 0.1, corner.y - 1.0), (corner.x - 0.1, corner.y + 0.1)));

    let s = framed(1.0, json!({ "line2": { "symbol": "flatness", "tol1": "0.1", "tol2": "0.2", "datums": ["A"] } }));
    let b = drawn(&s);
    let (x, h) = (b.max.x - 0.05, b.height());
    assert!(clicked(&s, x, b.min.y + h * 0.25), "on the longer line");
    assert!(!clicked(&s, x, b.max.y - h * 0.25), "over it, beside the shorter one");
    assert!(!fenced(&s, (x, b.max.y - h * 0.25), (x, b.max.y + 1.0)));
}

/// A block reference finds the frame in it at the same width.
#[test]
fn a_wide_frame_in_a_block_is_selected() {
    let mut s = framed(2.0, json!({ "tol1": "MMMM" }));
    let h = tolerance(&s).0;
    s.execute("block", &json!({ "name": "F", "base": [0, 0], "handles": [h], "keep": "convert" })).unwrap();
    let b = drawn(&s);
    let (x, y) = (b.max.x, b.center().y);
    assert!(fenced(&s, (x, y - 1.0), (x, y + 1.0)));
    assert!(!fenced(&s, (x + 0.02, y), (x + 1.0, y)));
}

/// Explodes a frame of colour 6, drawn with the Standard style's DIMCLRD and DIMCLRT, and returns
/// the colours of its (line-like, text) pieces.
fn exploded_colors(dimclrd: i64, dimclrt: i64) -> (Vec<Color>, Vec<Color>) {
    let mut s = Session::new();
    s.execute("dimstyle", &json!({ "name": "Standard", "DIMCLRD": dimclrd, "DIMCLRT": dimclrt })).unwrap();
    // Symbols of every sort: a circle, a circled material condition and a datum.
    s.execute("tolerance", &json!({ "at": [0, 0], "symbol": "position", "tol1": "%%c0.1(M)", "datums": ["A"] })).unwrap();
    let (h, t) = tolerance(&s);
    s.execute("chprop", &json!({ "handles": [h], "color": 6 })).unwrap();
    // The boxes are the frame's straight lines; every other piece is a symbol or text.
    let frame = render::tolerance_in(s.doc().unwrap(), &t).frame;
    s.execute("explode", &json!({ "handles": [h] })).unwrap();
    let d = s.doc().unwrap();
    let boxes: Vec<(Vec2, Vec2)> = frame
        .iter()
        .filter_map(|p| match p {
            GdtPrim::Line(v) => Some(v.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(!boxes.is_empty());
    let is_box = |k: &EntityKind| match k {
        EntityKind::Line(l) => boxes.iter().any(|(a, b)| near(l.a, a.to3(0.0)) && near(l.b, b.to3(0.0))),
        EntityKind::LwPolyline(p) => {
            p.vertices.windows(2).all(|w| boxes.iter().any(|(a, b)| (w[0].p - *a).len() < 1e-9 && (w[1].p - *b).len() < 1e-9))
        }
        _ => false,
    };
    let (frame, rest): (Vec<_>, Vec<_>) = d.model.iter().partition(|e| is_box(&e.kind));
    assert!(!frame.is_empty());
    assert!(rest.iter().any(|e| matches!(e.kind, EntityKind::Text(_))));
    assert!(rest.iter().any(|e| matches!(e.kind, EntityKind::Circle(_))));
    (frame.iter().map(|e| e.common.color).collect(), rest.iter().map(|e| e.common.color).collect())
}

/// The boxes keep DIMCLRD, the symbols and text DIMCLRT.
#[test]
fn explode_keeps_the_style_colors() {
    let (frame, rest) = exploded_colors(3, 1);
    assert!(frame.iter().all(|c| *c == Color::Index(3)), "{frame:?}");
    assert!(rest.iter().all(|c| *c == Color::Index(1)), "{rest:?}");
}

/// A ByBlock style colour is the frame's own colour.
#[test]
fn explode_with_byblock_style_colors_keeps_the_frame_color() {
    let (frame, rest) = exploded_colors(0, 0);
    assert!(frame.iter().chain(&rest).all(|c| *c == Color::Index(6)), "{frame:?} {rest:?}");
}

/// The text pieces lean as the frame's text is drawn: by the oblique angle of the dimension
/// style's text style.
#[test]
fn explode_keeps_the_text_style_slant() {
    for degrees in [0.0, 15.0] {
        let mut s = Session::new();
        s.execute("style", &json!({ "name": "Standard", "oblique": degrees })).unwrap();
        s.execute("tolerance", &json!({ "at": [0, 0], "symbol": "position", "tol1": "0.1", "datums": ["A"] })).unwrap();
        let h = tolerance(&s).0;
        s.execute("explode", &json!({ "handles": [h] })).unwrap();
        let d = s.doc().unwrap();
        let style = d.text_style("Standard").unwrap().oblique;
        assert_eq!(style != 0.0, degrees != 0.0);
        let slants: Vec<f64> = d
            .model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Text(t) => Some(t.oblique),
                _ => None,
            })
            .collect();
        assert!(!slants.is_empty() && slants.iter().all(|a| *a == style), "{degrees}: {slants:?}");
    }
}
