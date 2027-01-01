//! TCOUNT numbers the selected texts; TCASE changes the case of their letters (#4894).

use cadcraft_doc::{EntityKind, Handle};
use cadcraft_engine::Session;
use serde_json::{Value, json};

fn handle(v: &Value) -> String {
    v.get("handle").or_else(|| v.get("handles").and_then(|a| a.get(0))).and_then(Value::as_str).unwrap_or_else(|| panic!("no handle in {v}")).into()
}

fn text(s: &mut Session, at: [f64; 2], t: &str) -> String {
    handle(&s.execute("text", &json!({"at": at, "text": t, "height": 2})).unwrap())
}

fn kind<'a>(s: &'a Session, h: &str) -> &'a EntityKind {
    &s.doc().unwrap().entity(Handle::parse_hex(h).unwrap()).unwrap().kind
}

fn change(s: &mut Session, h: &str, f: impl FnOnce(&mut EntityKind)) {
    s.doc_mut().unwrap().modify_entity(Handle::parse_hex(h).unwrap(), |e| f(&mut e.kind)).unwrap();
}

/// What the object says, an attribute after another.
fn says(s: &Session, h: &str) -> String {
    match kind(s, h) {
        EntityKind::Text(t) => t.value.clone(),
        EntityKind::MText(m) => m.contents.clone(),
        EntityKind::AttDef(a) => a.text.value.clone(),
        EntityKind::Insert(i) => i.attribs.iter().map(|a| a.text.value.clone()).collect::<Vec<_>>().join("|"),
        EntityKind::Dimension(d) => d.text.clone(),
        EntityKind::MLeader(m) => m.text.as_ref().unwrap().contents.clone(),
        k => panic!("no text: {k:?}"),
    }
}

/// A block with the attributes `tags` (each a tag and its mode), and a reference to it with `values`.
fn door(s: &mut Session, name: &str, tags: &[(&str, &str)], values: Value) -> String {
    let mut hs = vec![handle(&s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap())];
    for (i, (tag, mode)) in tags.iter().enumerate() {
        let mut p = json!({"tag": tag, "default": "x", "at": [0, i], "height": 1});
        if !mode.is_empty() {
            p[*mode] = json!(true);
        }
        hs.push(handle(&s.execute("attdef", &p).unwrap()));
    }
    s.execute("block", &json!({"name": name, "base": [0, 0], "handles": hs, "mode": "delete"})).unwrap();
    handle(&s.execute("insert", &json!({"name": name, "at": [0, 0], "attribs": values})).unwrap())
}

/// Texts in line by eye are in one row though their heights differ by a hair, and the UCS says
/// which way the rows run.
#[test]
fn tcount_numbers_rows_and_columns() {
    let mut s = Session::new();
    // Drawn in no order: two rows of two, the second text of each row a little off.
    let (d, a) = (text(&mut s, [50.0, 0.3], "d"), text(&mut s, [0.0, 20.0], "a"));
    let (c, b) = (text(&mut s, [0.0, 0.0], "c"), text(&mut s, [50.0, 20.4], "b"));
    let all = [&a, &b, &c, &d];
    let order = |s: &mut Session, sort: &str| {
        let r = s.execute("tcount", &json!({"handles": [d, a, c, b], "sort": sort, "place": "overwrite"})).unwrap();
        assert_eq!(r["numbers"].as_array().map(Vec::len), Some(4), "{r}");
        all.map(|h| says(s, h)).join("")
    };
    assert_eq!(order(&mut s, "y"), "1234");
    s.undo().unwrap();
    assert_eq!(all.map(|h| says(&s, h)).join(""), "abcd", "one step of undo");
    assert_eq!(order(&mut s, "x"), "1324");
    assert_eq!(order(&mut s, "select"), "2431");
    // Seen with X pointing up, the left column is the top row, and reads from the bottom.
    s.execute("ucs", &json!({"option": "z", "angle": 90})).unwrap();
    assert_eq!(order(&mut s, "y"), "2413");
}

#[test]
fn tcount_places_the_number_and_passes_over_what_has_no_place_for_it() {
    let mut s = Session::new();
    let (a, b, c) = (text(&mut s, [0.0, 0.0], "C#"), text(&mut s, [5.0, 0.0], "none"), text(&mut s, [9.0, 0.0], "B#-#"));
    let r = s.execute("tcount", &json!({"handles": [a, b, c], "place": "find", "find": "#", "start": "01", "increment": 2})).unwrap();
    assert_eq!([&a, &b, &c].map(|h| says(&s, h)), ["C01", "none", "B03-03"]);
    assert_eq!((r["changed"].as_u64(), r["ignored"].as_u64()), (Some(2), Some(1)));
    assert_eq!(r["numbers"][1], json!({"handle": c, "number": "03"}));

    let m = handle(&s.execute("mtext", &json!({"at": [0, 9], "text": r"{\C1;Hall}", "height": 2})).unwrap());
    let line = handle(&s.execute("line", &json!({"points": [[0, 0], [5, 0]]})).unwrap());
    let r = s.execute("tcount", &json!({"handles": [line, m, a], "separator": ". "})).unwrap();
    assert_eq!((says(&s, &m).as_str(), says(&s, &a).as_str()), (r"{\C1;1. Hall}", "2. C01"));
    assert_eq!(r["ignored"], 1, "a line takes no number");

    for bad in [json!({"start": "x"}), json!({"place": "find"}), json!({"place": "top"}), json!({"sort": "z"}), json!({"separator": "\n"})] {
        let mut p = bad.clone();
        p["handles"] = json!([a]);
        assert!(s.execute("tcount", &p).is_err(), "{bad}");
    }
    assert_eq!(says(&s, &a), "2. C01");
}

#[test]
fn tcount_numbers_one_attribute_of_each_reference() {
    let mut s = Session::new();
    let one = door(&mut s, "ONE", &[("NO", "")], json!({"NO": "D"}));
    let two = door(&mut s, "TWO", &[("NAME", ""), ("NO", "")], json!({"NAME": "Hall", "NO": "D"}));
    // Which of the two to number is not guessed.
    let r = s.execute("tcount", &json!({"handles": [two, one], "place": "suffix", "separator": ""})).unwrap();
    assert_eq!((says(&s, &one).as_str(), says(&s, &two).as_str()), ("D1", "Hall|D"));
    assert!(r["message"].as_str().unwrap().contains("tag"), "{r}");
    s.execute("tcount", &json!({"handles": [two, one], "place": "overwrite", "tag": "no"})).unwrap();
    assert_eq!((says(&s, &one).as_str(), says(&s, &two).as_str()), ("2", "Hall|1"));
}

/// ATTMODE 2 brings back Invisible attributes only: one hidden with its definition by a visibility
/// state is not drawn, so it is not changed and doesn't make a reference ambiguous.
#[test]
fn attributes_a_visibility_state_hides_are_left_alone() {
    let mut s = Session::new();
    let at = door(&mut s, "D", &[("NO", ""), ("MARK", "")], json!({"NO": "d1", "MARK": "k9"}));
    let hide = |s: &mut Session, h: &str, n: usize| {
        change(s, h, |k| {
            let EntityKind::Insert(i) = k else { panic!() };
            i.attribs[n].modes.hidden = true;
        });
    };
    hide(&mut s, &at, 1);
    for mode in ["normal", "on"] {
        s.execute("attdisp", &json!({"mode": mode})).unwrap();
        s.execute("tcase", &json!({"handles": [at], "case": "upper"})).unwrap();
        assert_eq!(says(&s, &at), "D1|k9", "{mode}");
        s.execute("tcount", &json!({"handles": [at], "place": "overwrite", "start": 2})).unwrap();
        assert_eq!(says(&s, &at), "2|k9", "{mode}");
        s.undo().unwrap();
    }
    // A tag that is asked for is numbered though it is hidden, but one that is drawn comes first.
    s.execute("tcount", &json!({"handles": [at], "place": "overwrite", "tag": "MARK"})).unwrap();
    assert_eq!(says(&s, &at), "D1|1");
    let two = door(&mut s, "TWO", &[("NO", ""), ("NAME", "")], json!({"NO": "a", "NAME": "b"}));
    change(&mut s, &two, |k| {
        let EntityKind::Insert(i) = k else { panic!() };
        i.attribs[1].tag = "NO".into();
    });
    hide(&mut s, &two, 0);
    s.execute("tcount", &json!({"handles": [two], "place": "overwrite", "tag": "NO"})).unwrap();
    assert_eq!(says(&s, &two), "a|1");
}

/// With ATTDISP Off no attribute is drawn: none is changed or numbered, and no tag is asked for,
/// but a tag that is asked for still reaches one that is not constant.
#[test]
fn no_attribute_is_changed_while_attdisp_is_off() {
    let mut s = Session::new();
    let at = door(&mut s, "D", &[("NO", ""), ("MARK", "")], json!({"NO": "d1", "MARK": "k9"}));
    let one = door(&mut s, "ONE", &[("NO", "")], json!({"NO": "d2"}));
    s.execute("attdisp", &json!({"mode": "off"})).unwrap();
    let r = s.execute("tcase", &json!({"handles": [at, one], "case": "upper"})).unwrap();
    assert_eq!((says(&s, &at).as_str(), says(&s, &one).as_str(), r["changed"].as_u64()), ("d1|k9", "d2", Some(0)));
    let r = s.execute("tcount", &json!({"handles": [at, one], "place": "overwrite"})).unwrap();
    assert_eq!((says(&s, &at).as_str(), says(&s, &one).as_str(), r["changed"].as_u64()), ("d1|k9", "d2", Some(0)));
    assert!(r["message"].is_null(), "no attribute is drawn, so none is ambiguous: {r}");
    s.execute("tcount", &json!({"handles": [at, one], "place": "overwrite", "tag": "mark"})).unwrap();
    assert_eq!((says(&s, &at).as_str(), says(&s, &one).as_str()), ("d1|1", "d2"));
    // The command line asks for no tag either: nothing is drawn to number.
    s.set_selection(vec![Handle::parse_hex(&at).unwrap()]);
    s.cmdline("TCOUNT").unwrap();
    assert!(s.current_prompt().is_some_and(|p| p.message.contains("sort")), "{:?}", s.current_prompt());
}

/// An attribute definition by itself, and a multileader's text.
#[test]
fn definitions_and_multileaders_are_numbered_and_recased() {
    let mut s = Session::new();
    let def = handle(&s.execute("attdef", &json!({"tag": "NO", "default": "door", "at": [0, 0], "height": 1})).unwrap());
    let ld = handle(&s.execute("mleader", &json!({"points": [[0, 0], [5, 5]], "text": "note"})).unwrap());
    let r = s.execute("tcount", &json!({"handles": [def, ld]})).unwrap();
    assert_eq!(r["changed"], 2, "{r}");
    s.execute("tcase", &json!({"handles": [def, ld], "case": "upper"})).unwrap();
    assert_eq!((says(&s, &def).as_str(), says(&s, &ld).as_str()), ("1 DOOR", "2 NOTE"));
    let EntityKind::AttDef(a) = kind(&s, &def) else { panic!() };
    assert_eq!(a.tag, "NO");
}

/// While a block is edited in place, the rest of the drawing stays as it is.
#[test]
fn texts_outside_the_working_set_are_left_alone() {
    let mut s = Session::new();
    let inside = text(&mut s, [0.0, 0.0], "in");
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [inside], "mode": "delete"})).unwrap();
    let ins = handle(&s.execute("insert", &json!({"name": "B", "at": [0, 0]})).unwrap());
    let out = text(&mut s, [0.0, 9.0], "out");
    s.execute("refedit", &json!({"handle": ins})).unwrap();
    for (cmd, p) in [("tcount", json!({"handles": [out]})), ("tcase", json!({"handles": [out], "case": "upper"}))] {
        let r = s.execute(cmd, &p).unwrap();
        assert_eq!(r["changed"], 0, "{cmd}: {r}");
        assert_eq!(says(&s, &out), "out", "{cmd}");
    }
}

/// The number of a text on a locked layer is not used up, and nothing is left to undo when no
/// text changes.
#[test]
fn locked_layers_are_left_alone() {
    let mut s = Session::new();
    let (a, b) = (text(&mut s, [0.0, 0.0], "a"), text(&mut s, [9.0, 0.0], "b"));
    s.execute("layer.new", &json!({"name": "L"})).unwrap();
    s.execute("properties.set", &json!({"handles": [a], "layer": "L"})).unwrap();
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    let r = s.execute("tcount", &json!({"handles": [a, b]})).unwrap();
    assert_eq!((says(&s, &a).as_str(), says(&s, &b).as_str(), r["locked"].as_u64()), ("a", "1 b", Some(1)));
    let r = s.execute("tcase", &json!({"handles": [a], "case": "upper"})).unwrap();
    assert_eq!((says(&s, &a).as_str(), r["changed"].as_u64(), r["locked"].as_u64()), ("a", Some(0), Some(1)));
    s.undo().unwrap();
    assert_eq!(says(&s, &b), "b", "TCASE changed nothing, so undo takes back TCOUNT");
}

#[test]
fn tcase_changes_every_text_a_drawing_shows() {
    let mut s = Session::new();
    let t = text(&mut s, [0.0, 0.0], "%%uwall%%u");
    let m = handle(&s.execute("mtext", &json!({"at": [0, 9], "text": r"{\H2x;hall}\Proom", "height": 2})).unwrap());
    let at = door(&mut s, "D", &[("NO", ""), ("MAKER", ""), ("CODE", "invisible")], json!({"NO": "d1", "CODE": "k9"}));
    // As a file may have it: CADCraft gives a reference no attribute for a constant one.
    change(&mut s, &at, |k| {
        if let EntityKind::Insert(i) = k {
            i.attribs[1].constant = true
        }
    });
    let dim = handle(&s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [9, 0], "at": [0, 5]})).unwrap());
    change(&mut s, &dim, |k| {
        if let EntityKind::Dimension(d) = k {
            d.text = r"<> clear\Xmin".into();
            d.block = Some("*D1".into());
        }
    });
    // The block stands for the picture a file gave the dimension.
    std::sync::Arc::make_mut(s.doc_mut().unwrap().blocks.get_mut("*D1").unwrap()).generated = false;
    let ld = handle(&s.execute("mleader", &json!({"points": [[0, 0], [5, 5]], "text": "note"})).unwrap());
    let r = s.execute("tcase", &json!({"handles": [t, m, at, dim, ld], "case": "upper"})).unwrap();
    assert_eq!(r["changed"], 5, "{r}");
    assert_eq!([&t, &m, &dim, &ld].map(|h| says(&s, h)), ["%%uWALL%%u", r"{\H2x;HALL}\PROOM", r"<> CLEAR\XMIN", "NOTE"]);
    assert_eq!(says(&s, &at), "D1|x|k9", "constant and hidden attributes stay");
    let EntityKind::Dimension(d) = kind(&s, &dim) else { panic!() };
    assert_eq!(d.block, None, "the picture of the old text");
    // Hidden attributes that ATTMODE shows are there to be changed.
    s.execute("attdisp", &json!({"mode": "on"})).unwrap();
    s.execute("tcase", &json!({"handles": [at], "case": "upper"})).unwrap();
    assert_eq!(says(&s, &at), "D1|x|K9");
    assert!(s.execute("tcase", &json!({"handles": [t], "case": "big"})).is_err());
}

/// A cell a formula fills is worked out, not typed: it stays, and its table is worked out again.
#[test]
fn tcase_changes_table_cells_but_not_formulas() {
    let mut s = Session::new();
    let h = handle(&s.execute("table", &json!({"at": [0, 0], "rows": 2, "cols": 2, "cells": [["door", "wall"], ["2", "x"]]})).unwrap());
    change(&mut s, &h, |k| {
        let EntityKind::Table(t) = k else { panic!() };
        let c = t.cells.last_mut().unwrap().last_mut().unwrap();
        (c.text, c.formula) = ("abc".into(), Some("=1+1".into()));
    });
    s.execute("tcase", &json!({"handles": [h], "case": "upper"})).unwrap();
    let EntityKind::Table(t) = kind(&s, &h) else { panic!() };
    let all: Vec<&str> = t.cells.iter().flatten().map(|c| c.text.as_str()).collect();
    assert!(all.contains(&"DOOR") && all.contains(&"WALL"), "{all:?}");
    let c = t.cells.last().unwrap().last().unwrap();
    assert_eq!((c.text.as_str(), c.formula.as_deref()), ("2", Some("=1+1")));
}

/// A multiline attribute keeps the formatting of its multiline text, which is what is drawn.
#[test]
fn multiline_attributes_keep_their_formatting() {
    let mut s = Session::new();
    let at = door(&mut s, "D", &[("NOTE", "")], json!({"NOTE": "x"}));
    let m = handle(&s.execute("mtext", &json!({"at": [0, 9], "text": r"{\H2x;hall}\Proom", "height": 2})).unwrap());
    let EntityKind::MText(mtext) = kind(&s, &m).clone() else { panic!() };
    change(&mut s, &at, |k| {
        let EntityKind::Insert(i) = k else { panic!() };
        i.attribs[0].text.value = "hall\nroom".into();
        i.attribs[0].multiline = Some(cadcraft_doc::MultilineAttrib { mtext, read_as: "hall\nroom".into() });
    });
    s.execute("tcase", &json!({"handles": [at], "case": "title"})).unwrap();
    s.execute("tcount", &json!({"handles": [at]})).unwrap();
    let EntityKind::Insert(i) = kind(&s, &at) else { panic!() };
    assert_eq!(i.attribs[0].text.value, "1 Hall\nRoom");
    assert_eq!(i.attribs[0].multiline_text().unwrap().contents, r"{\H2x;1 Hall}\PRoom");
}

/// Typed at the command line, prompts and all; the texts selected first are taken.
#[test]
fn both_run_at_the_command_line() {
    let mut s = Session::new();
    let (a, b) = (text(&mut s, [0.0, 0.0], "wall"), text(&mut s, [0.0, 9.0], "door"));
    let pick = |s: &mut Session, hs: &[&String]| s.set_selection(hs.iter().map(|h| Handle::parse_hex(h).unwrap()).collect());
    let run = |s: &mut Session, typed: &[&str]| {
        for t in typed {
            s.cmdline(t).unwrap();
        }
        assert!(s.current_prompt().is_none(), "{typed:?}: {:?}", s.current_prompt());
    };
    pick(&mut s, &[&a, &b]);
    run(&mut s, &["TCOUNT", "Y", "10,5", "S"]);
    assert_eq!((says(&s, &a).as_str(), says(&s, &b).as_str()), ("wall 15", "door 10"));
    pick(&mut s, &[&a, &b]);
    run(&mut s, &["TCOUNT", "", "no", "", "F", "", "wall"]);
    assert_eq!((says(&s, &a).as_str(), says(&s, &b).as_str()), ("1 15", "door 10"));
    assert!(s.log.iter().any(|l| l.contains("1 object passed over")), "the one without the text: {:?}", s.log);
    pick(&mut s, &[&b]);
    run(&mut s, &["TCASE", "T"]);
    assert_eq!(says(&s, &b), "Door 10");
    pick(&mut s, &[&b]);
    run(&mut s, &["TCASE", "O"]);
    assert_eq!(says(&s, &b), "dOOR 10");

    let two = door(&mut s, "TWO", &[("NAME", ""), ("NO", "")], json!({"NAME": "Hall", "NO": "D"}));
    pick(&mut s, &[&two]);
    run(&mut s, &["TCOUNT", "NO", "", "", "O"]);
    assert_eq!(says(&s, &two), "Hall|1");

    // The tag offered is one of a block that can be changed, not of one on a locked layer.
    let other = door(&mut s, "OTHER", &[("KEY", ""), ("SIZE", "")], json!({"KEY": "K", "SIZE": "S"}));
    s.execute("layer.new", &json!({"name": "Locked"})).unwrap();
    s.execute("properties.set", &json!({"handles": [two], "layer": "Locked"})).unwrap();
    s.execute("layer.set", &json!({"name": "Locked", "locked": true})).unwrap();
    pick(&mut s, &[&two, &other]);
    run(&mut s, &["TCOUNT", "", "", "", "O"]);
    assert_eq!((says(&s, &two).as_str(), says(&s, &other).as_str()), ("Hall|1", "1|S"));
}

/// Damaged codes are read without a panic, and give a text that reads the same way again.
#[test]
fn damaged_codes_are_survived() {
    let mut s = Session::new();
    let h = text(&mut s, [0.0, 0.0], "x");
    let m = handle(&s.execute("mtext", &json!({"at": [0, 9], "text": "x", "height": 2})).unwrap());
    let deep = "{".repeat(50_000);
    for t in ["\\", "%%", "%", "%%9", "\\U+", "\\U+12", "\\U+D800", "\\M+", "\\M+5é", "\\S", "\\Sa\\", "\\Hé", "}}}{", "\\é", "é%%é", "", &deep]
    {
        for case in ["upper", "title", "sentence", "lower", "toggle"] {
            change(&mut s, &h, |k| {
                if let EntityKind::Text(x) = k {
                    x.value = t.into()
                }
            });
            change(&mut s, &m, |k| {
                if let EntityKind::MText(x) = k {
                    x.contents = t.into()
                }
            });
            s.execute("tcase", &json!({"handles": [h, m], "case": case})).unwrap();
        }
        for place in ["prefix", "suffix", "overwrite", "find"] {
            change(&mut s, &h, |k| {
                if let EntityKind::Text(x) = k {
                    x.value = t.into()
                }
            });
            change(&mut s, &m, |k| {
                if let EntityKind::MText(x) = k {
                    x.contents = t.into()
                }
            });
            s.execute("tcount", &json!({"handles": [h, m], "place": place, "find": "é"})).unwrap();
            if place != "find" {
                assert!(cadcraft_fonts::plain_mtext(&says(&s, &m)).contains('2'), "{t:?} {place}: {}", says(&s, &m));
            }
        }
    }
}

/// A letter of a symbol font is the code of a symbol: a text whose style uses one keeps it, and a
/// run in another font inside it changes.
#[test]
fn tcase_leaves_the_symbols_of_a_text_styles_font() {
    let mut s = Session::new();
    s.execute("style", &json!({"name": "SYM", "font": "gdt.shx", "current": false})).unwrap();
    let t = text(&mut s, [0.0, 0.0], "n");
    let m = handle(&s.execute("mtext", &json!({"at": [0, 9], "text": r"n{\fArial|b0;typ}", "height": 2})).unwrap());
    let at = door(&mut s, "D", &[("SIGN", ""), ("NO", "")], json!({"SIGN": "n", "NO": "d1"}));
    let dims = [(); 2].map(|()| handle(&s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [9, 0], "at": [0, 5]})).unwrap()));
    let cells = handle(&s.execute("table", &json!({"at": [0, 0], "rows": 2, "cols": 1, "cells": [["n"], ["n"]]})).unwrap());
    change(&mut s, &t, |k| {
        let EntityKind::Text(t) = k else { panic!() };
        t.style = "sym".into();
    });
    change(&mut s, &m, |k| {
        let EntityKind::MText(m) = k else { panic!() };
        m.style = "SYM".into();
    });
    change(&mut s, &at, |k| {
        let EntityKind::Insert(i) = k else { panic!() };
        i.attribs[0].text.style = "SYM".into();
    });
    for (h, style) in dims.iter().zip(["SYM", "Standard"]) {
        change(&mut s, h, |k| {
            let EntityKind::Dimension(d) = k else { panic!() };
            d.text = "n<>".into();
            d.overrides.insert("textStyle".into(), json!(style));
        });
    }
    // A cell in the Title cell style, and one in Data.
    change(&mut s, &cells, |k| {
        let EntityKind::Table(t) = k else { panic!() };
        t.cells[0][0].style = "Title".into();
    });
    s.execute("tablestyle", &json!({"name": "Standard", "cellStyle": {"name": "Data", "textStyle": "SYM"}})).unwrap();
    s.execute("tcase", &json!({"handles": [t, m, at, dims[0], dims[1], cells], "case": "upper"})).unwrap();
    assert_eq!([&t, &m, &at].map(|h| says(&s, h)), ["n", r"n{\fArial|b0;TYP}", "n|D1"]);
    assert_eq!([&dims[0], &dims[1]].map(|h| says(&s, h)), ["n<>", "N<>"]);
    let EntityKind::Table(tb) = kind(&s, &cells) else { panic!() };
    let row = |r: usize| tb.cells[r][0].text.as_str();
    assert_eq!((row(0), row(1)), ("N", "n"));
}
