//! LISP `textbox` (#3676): the smallest box around a TEXT as drawn, relative to its insertion
//! point and unrotated.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};
use cadcraft_engine::doc::Space;
use serde_json::json;

fn session() -> Session {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    Session::new()
}

/// The value of `code` as LISP prints it.
fn lisp(s: &mut Session, code: &str) -> String {
    let r = s.execute("lisp", &json!({ "code": code })).unwrap();
    r["value"].as_str().unwrap().to_string()
}

/// `(textbox …)` as [min x, min y, max x, max y]; None for nil.
fn textbox(s: &mut Session, elist: &str) -> Option<[f64; 4]> {
    let v = lisp(s, &format!("(textbox {elist})"));
    if v == "nil" {
        return None;
    }
    let n: Vec<f64> = v.replace(['(', ')'], " ").split_whitespace().map(|x| x.parse().unwrap()).collect();
    assert_eq!(n.len(), 6, "{v}");
    Some([n[0], n[1], n[3], n[4]])
}

/// `(textbox …)`'s corners as exact LISP reals, without the six-significant-digit
/// print round trip: scaling relations are checked against the real coordinates,
/// not their printed rounding.
fn textbox_exact(s: &mut Session, elist: &str) -> Option<[f64; 4]> {
    use cadcraft_engine::lisp::value::Value as Lisp;
    match s.lisp_eval(&format!("(textbox {elist})"), false, true, Vec::new()).unwrap() {
        Some(Ok(Lisp::Nil)) => None,
        Some(Ok(v)) => {
            let pts: Vec<Vec<f64>> =
                v.iter().map(|p| p.iter().map(|x| x.as_number().unwrap_or_else(|| panic!("{x:?} is not a number"))).collect()).collect();
            assert_eq!(pts.len(), 2, "{v:?}");
            let (lo, hi) = (&pts[0], &pts[1]);
            assert!(lo.len() >= 2 && hi.len() >= 2, "{v:?}");
            Some([lo[0], lo[1], hi[0], hi[1]])
        }
        other => panic!("(textbox {elist}) returned {other:?}"),
    }
}

fn width(b: [f64; 4]) -> f64 {
    b[2] - b[0]
}

#[test]
fn textbox_measures_text_as_drawn() {
    let mut s = session();
    let short = textbox(&mut s, "'((1 . \"AB\"))").expect("a list with only the string");
    let long = textbox(&mut s, "'((1 . \"ABCDEFGH\"))").unwrap();
    assert!(width(long) > width(short), "{long:?} {short:?}");
    assert!(short[0] < short[2] && short[1] < short[3], "{short:?}");

    // Height 40 against the default TEXTSIZE: every edge scales by their ratio.
    let size: f64 = lisp(&mut s, "(getvar \"TEXTSIZE\")").parse().unwrap();
    let exact_short = textbox_exact(&mut s, "'((1 . \"AB\"))").expect("a list with only the string");
    let tall = textbox_exact(&mut s, "'((1 . \"AB\") (40 . 40.0))").unwrap();
    for i in 0..4 {
        assert!((tall[i] - exact_short[i] * 40.0 / size).abs() <= 1e-6 * 40.0, "{tall:?} {exact_short:?}");
    }
    let wide = textbox_exact(&mut s, "'((1 . \"AB\") (41 . 2.0))").unwrap();
    assert!((width(wide) - 2.0 * width(exact_short)).abs() <= 1e-9 + 1e-6 * width(exact_short), "{wide:?} {exact_short:?}");

    // The box is the drawn text's: letters that reach below the baseline lower its first corner,
    // which capitals leave at about the insertion point.
    let low = textbox(&mut s, "'((1 . \"gyp\"))").unwrap();
    assert!(low[1] < short[1] && short[1] > -0.05 * size, "{low:?} {short:?}");
    // A string that draws nothing still has its advance and height.
    let blank = textbox(&mut s, "'((1 . \"   \"))").expect("spaces");
    assert!(blank[0] == 0.0 && blank[1] == 0.0 && blank[2] > 0.0 && blank[3] > 0.0, "{blank:?}");

    // A text too long to shape in bounded memory is an error that names the function, and one
    // well under the limit still measures.
    let long_text = |n: usize| json!({ "code": format!("(textbox '((1 . \"{}\")))", "8".repeat(n)) });
    let refused = s.execute("lisp", &long_text(1_000_000)).unwrap();
    assert!(refused["error"].as_str().is_some_and(|e| e.contains("textbox")), "{refused}");
    let measured = s.execute("lisp", &long_text(1_000)).unwrap();
    assert!(measured["error"].is_null() && measured["value"] != "nil", "{measured}");

    // Not a text: nil.
    assert_eq!(textbox(&mut s, "'((0 . \"LINE\") (10 0.0 0.0 0.0) (11 5.0 5.0 0.0) (1 . \"x\"))"), None);
    assert_eq!(textbox(&mut s, "'((0 . \"TEXT\") (40 . 1.0))"), None, "no string");
    assert_eq!(textbox(&mut s, "nil"), None);

    // The box holds what the renderer draws for the text at the origin, control codes included.
    lisp(&mut s, "(entmake '((0 . \"TEXT\") (10 0.0 0.0 0.0) (40 . 2.5) (51 . 0.3) (1 . \"%%uAgy%%d jQ\")))");
    let drawn = textbox_exact(&mut s, "(entget (entlast))").unwrap();
    let list = cadcraft_engine::render::build(s.doc().unwrap(), &Space::Model, &Default::default());
    let ink: Vec<_> = list.verts.iter().chain(&list.tris).collect();
    assert!(!ink.is_empty());
    let tol = 1e-6 * 2.5;
    for p in ink {
        assert!(p.x >= drawn[0] - tol && p.x <= drawn[2] + tol && p.y >= drawn[1] - tol && p.y <= drawn[3] + tol, "{p:?} outside {drawn:?}");
    }
    // Insertion point and rotation are not applied.
    lisp(&mut s, "(entmake '((0 . \"TEXT\") (10 100.0 50.0 0.0) (40 . 2.5) (50 . 0.7) (51 . 0.3) (1 . \"%%uAgy%%d jQ\")))");
    let moved = textbox_exact(&mut s, "(entget (entlast))").unwrap();
    for i in 0..4 {
        assert!((moved[i] - drawn[i]).abs() <= tol, "{moved:?} {drawn:?}");
    }
}
