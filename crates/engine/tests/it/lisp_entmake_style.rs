//! `entmake` of a STYLE list adds a text style, as AutoCAD does (#3130).

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec, set_object_records};

fn session() -> Session {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    set_object_records(cadcraft_io::object_records);
    Session::new()
}

const MAKE: &str = r#"(setq r (entmake '((0 . "STYLE") (100 . "AcDbSymbolTableRecord") (100 . "AcDbTextStyleTableRecord")
    (2 . "MyStyle") (70 . 0) (40 . 2.5) (41 . 0.8) (50 . 0.2617993877991494) (71 . 2) (42 . 2.5) (3 . "arial.ttf") (4 . ""))))"#;

/// A style copied from its own list leans as the first: both sides give the angle in radians (#4473).
#[test]
fn a_style_copied_from_its_entget_list_leans_the_same() {
    let mut s = session();
    s.cmdline(MAKE).unwrap();
    s.cmdline("(setq e (entget (tblobjname \"STYLE\" \"MyStyle\")))").unwrap();
    s.cmdline("(setq r (entmake (subst (cons 2 \"Copy\") (assoc 2 e) e)))").unwrap();
    let d = s.doc().unwrap();
    let (a, b) = (d.text_style("MyStyle").unwrap().oblique, d.text_style("Copy").expect("the copy").oblique);
    assert!(a > 0.0 && (a - b).abs() < 1e-9, "{a} {b}");
}

/// A file may give a slant to the left as 345° (#4557): the copy leans as the style does.
#[test]
fn a_style_leaning_left_by_a_positive_angle_can_be_copied() {
    let mut s = session();
    s.cmdline(MAKE).unwrap();
    let angle = 345f64.to_radians();
    s.doc_mut().unwrap().text_styles.iter_mut().find(|st| st.name == "MyStyle").unwrap().oblique = angle;
    s.cmdline("(setq e (entget (tblobjname \"STYLE\" \"MyStyle\")))").unwrap();
    s.cmdline("(setq r (entmake (subst (cons 2 \"Copy\") (assoc 2 e) e)))").unwrap();
    let copy = s.doc().unwrap().text_style("Copy").expect("the copy").oblique;
    assert!((copy.tan() - angle.tan()).abs() < 1e-9, "{copy}");
}

/// A slant of 85° and some turns is still within the limit after the turns are taken off.
#[test]
fn a_slant_at_the_limit_plus_turns_can_be_made() {
    let mut s = session();
    let angle = 85f64.to_radians() + 5.0 * std::f64::consts::TAU;
    s.cmdline(&format!("(setq r (entmake '((0 . \"STYLE\") (2 . \"Edge\") (70 . 0) (40 . 2.5) (41 . 0.8) (50 . {angle:?}))))")).unwrap();
    let made = s.doc().unwrap().text_style("Edge").expect("the style").oblique;
    assert!((made - 85f64.to_radians()).abs() < 1e-9, "{made}");
}

/// The twist of a named view is in radians too.
#[test]
fn a_views_entget_list_gives_its_twist_in_radians() {
    let mut s = session();
    let twist = std::f64::consts::FRAC_PI_6;
    let mut v = cadcraft_doc::NamedView { name: "Turned".into(), ..Default::default() };
    (v.height, v.width, v.twist) = (10.0, 10.0, twist);
    s.doc_mut().unwrap().views.push(v);
    s.cmdline("(setq a (cdr (assoc 50 (entget (tblobjname \"VIEW\" \"Turned\")))))").unwrap();
    assert!((s.lisp_var("A").as_number().unwrap() - twist).abs() < 1e-9);
}

#[test]
fn entmake_style_creates_the_text_style() {
    let mut s = session();
    let before = s.doc().unwrap().text_styles.len();
    s.cmdline(MAKE).unwrap();
    let d = s.doc().unwrap();
    let st = d.text_style("MyStyle").expect("style was made");
    assert_eq!((st.height, st.width_factor, st.font.as_str(), st.backwards), (2.5, 0.8, "arial.ttf", true));
    assert!((st.oblique - 0.2617993877991494).abs() < 1e-12);
    assert_eq!(d.text_styles.len(), before + 1);
    // A second make of the same name (any case) or an empty name makes nothing.
    s.cmdline("(setq r2 (entmake '((0 . \"STYLE\") (2 . \"mystyle\") (70 . 0))))").unwrap();
    s.cmdline("(setq r3 (entmake '((0 . \"STYLE\") (2 . \"\") (70 . 0))))").unwrap();
    assert_eq!(s.doc().unwrap().text_styles.len(), before + 1);
    // Text where a number belongs makes nothing, rather than reading as zero and passing.
    s.cmdline("(setq r4 (entmake '((0 . \"STYLE\") (2 . \"BadHeight\") (70 . 0) (40 . \"bad\"))))").unwrap();
    s.cmdline("(setq r5 (entmake '((0 . \"STYLE\") (2 . \"BadFlags\") (70 . \"bad\"))))").unwrap();
    assert_eq!(s.doc().unwrap().text_styles.len(), before + 1);
    assert!(s.doc().unwrap().text_style("BadHeight").is_none());
    assert!(s.doc().unwrap().text_style("BadFlags").is_none());
    // A numeric zero height is a height, and an omitted one keeps the default.
    s.cmdline("(setq r6 (entmake '((0 . \"STYLE\") (2 . \"ZeroHeight\") (70 . 0) (40 . 0))))").unwrap();
    s.cmdline("(setq r7 (entmake '((0 . \"STYLE\") (2 . \"NoHeight\") (70 . 0))))").unwrap();
    assert_eq!(s.doc().unwrap().text_style("ZeroHeight").map(|st| st.height), Some(0.0));
    assert_eq!(s.doc().unwrap().text_style("NoHeight").map(|st| st.height), Some(0.0));
}

#[test]
fn entmake_style_refuses_what_style_cannot_make() {
    let mut s = session();
    let before = s.doc().unwrap().text_styles.len();
    // A shape-file record (70 bit 1) isn't a text style; an oblique angle past ±85° or width factor > 100 is out of STYLE's range.
    s.cmdline("(setq r8 (entmake '((0 . \"STYLE\") (2 . \"Shapes\") (70 . 1) (3 . \"shapes.shx\"))))").unwrap();
    s.cmdline("(setq r9 (entmake '((0 . \"STYLE\") (2 . \"Steep\") (70 . 0) (50 . 1.5))))").unwrap();
    s.cmdline("(setq r10 (entmake '((0 . \"STYLE\") (2 . \"SteepBack\") (70 . 0) (50 . -1.5))))").unwrap();
    s.cmdline("(setq r12 (entmake '((0 . \"STYLE\") (2 . \"TooWide\") (70 . 0) (41 . 101.0))))").unwrap();
    assert!(s.lisp_var("R8").is_nil() && s.lisp_var("R9").is_nil() && s.lisp_var("R10").is_nil() && s.lisp_var("R12").is_nil());
    assert!(s.doc().unwrap().text_style("TooWide").is_none());
    assert_eq!(s.doc().unwrap().text_styles.len(), before);
    s.cmdline("(setq m (getvar \"DBMOD\"))").unwrap();
    assert_eq!(s.lisp_var("M").as_number(), Some(0.0));
    assert!(!s.state().unwrap().is_dirty());
    // Just inside the limit still makes the style.
    s.cmdline("(setq r11 (entmake '((0 . \"STYLE\") (2 . \"Leaning\") (70 . 0) (50 . 1.48))))").unwrap();
    assert!(!s.lisp_var("R11").is_nil());
    assert!(s.doc().unwrap().text_style("Leaning").is_some());
    s.cmdline("(setq r13 (entmake '((0 . \"STYLE\") (2 . \"MaxWidth\") (70 . 0) (41 . 100.0))))").unwrap();
    assert!(!s.lisp_var("R13").is_nil());
    assert_eq!(s.doc().unwrap().text_style("MaxWidth").map(|st| st.width_factor), Some(100.0));
}

#[test]
fn entmake_style_takes_names_and_fonts_as_text_only() {
    let mut s = session();
    let before = s.doc().unwrap().text_styles.len();
    s.cmdline("(setq a (entmake '((0 . \"STYLE\") (2 . 42) (70 . 0))))").unwrap();
    s.cmdline("(setq b (entmake '((0 . \"STYLE\") (2 . \"NumFont\") (70 . 0) (3 . 5))))").unwrap();
    s.cmdline("(setq c (entmake '((0 . \"STYLE\") (2 . \"NumBig\") (70 . 0) (4 . 5))))").unwrap();
    assert!(s.lisp_var("A").is_nil() && s.lisp_var("B").is_nil() && s.lisp_var("C").is_nil());
    assert_eq!(s.doc().unwrap().text_styles.len(), before);
    assert!(!s.state().unwrap().is_dirty());
}

#[test]
fn entmake_style_reads_the_xdata_of_a_truetype_or_annotative_style() {
    let mut s = session();
    let before = s.doc().unwrap().text_styles.len();
    // AutoCAD stores a TrueType style with an empty font file and the typeface in ACAD xdata.
    s.cmdline(r#"(setq a (entmake '((0 . "STYLE") (2 . "T") (70 . 0) (3 . "") (-3 ("ACAD" (1000 . "Arial") (1071 . 34))))))"#).unwrap();
    assert!(!s.lisp_var("A").is_nil());
    assert_eq!(s.doc().unwrap().text_style("T").map(|st| st.font.clone()).as_deref(), Some("Arial"));
    // A font file wins over the typeface.
    s.cmdline(r#"(setq b (entmake '((0 . "STYLE") (2 . "F") (70 . 0) (3 . "romans.shx") (-3 ("ACAD" (1000 . "Arial"))))))"#).unwrap();
    assert_eq!(s.doc().unwrap().text_style("F").map(|st| st.font.clone()).as_deref(), Some("romans.shx"));
    // AcadAnnotative xdata with its flag set makes the style annotative.
    let anno = |flag: i32| {
        format!(
            r#"(setq r (entmake '((0 . "STYLE") (2 . "An{flag}") (70 . 0) (3 . "romans.shx")
              (-3 ("AcadAnnotative" (1000 . "AnnotativeData") (1002 . "{{") (1070 . 1) (1070 . {flag}) (1002 . "}}"))))))"#
        )
    };
    s.cmdline(&anno(1)).unwrap();
    assert!(s.doc().unwrap().text_style("An1").is_some_and(|st| st.annotative));
    s.cmdline(&anno(0)).unwrap();
    assert!(s.doc().unwrap().text_style("An0").is_some_and(|st| !st.annotative));
    let made = s.doc().unwrap().text_styles.len();
    assert_eq!(made, before + 4);
    // A bad -3 group, an application the style can't keep and CADCraft's own data are refused.
    for (i, x) in
        ["(-3 . 7)", "(-3 (\"ACME\" (1000 . \"x\")))", "(-3 (\"CADCRAFT\" (1000 . \"FONT\") (1000 . \"Arial\")))", "(-3 (\"ACAD\" (1999 . \"x\")))"]
            .iter()
            .enumerate()
    {
        s.cmdline(&format!("(setq r (entmake '((0 . \"STYLE\") (2 . \"Bad{i}\") (70 . 0) {x})))")).unwrap();
        assert!(s.lisp_var("R").is_nil(), "{x}");
        assert!(s.doc().unwrap().text_style(&format!("Bad{i}")).is_none(), "{x}");
    }
    assert_eq!(s.doc().unwrap().text_styles.len(), made);
}

#[test]
fn entmake_style_redraws_the_dimensions_that_use_its_name() {
    use cadcraft_engine::doc::EntityKind;
    use serde_json::json;
    let mut s = session();
    let dim = s.execute("dimlinear", &json!({ "p1": [0, 5], "p2": [40, 15], "at": [20, 40] })).unwrap();
    let h = dim["handle"].as_str().or_else(|| dim["handles"][0].as_str()).and_then(cadcraft_engine::doc::Handle::parse_hex).unwrap();
    let other = s.execute("dimlinear", &json!({ "p1": [0, 5], "p2": [40, 15], "at": [20, 60] })).unwrap();
    let h2 = other["handle"].as_str().or_else(|| other["handles"][0].as_str()).and_then(cadcraft_engine::doc::Handle::parse_hex).unwrap();
    // Dimensions read from a file with their geometry blocks; the first names a style that isn't there yet.
    for (handle, style) in [(h, "Fresh"), (h2, "Elsewhere")] {
        s.doc_mut()
            .unwrap()
            .modify_entity(handle, |e| {
                if let EntityKind::Dimension(dm) = &mut e.kind {
                    dm.block = Some("*D1".into());
                    dm.overrides.insert("textStyle".into(), json!(style));
                }
            })
            .unwrap();
    }
    std::sync::Arc::make_mut(s.doc_mut().unwrap().blocks.get_mut("*D1").unwrap()).generated = false;
    s.cmdline(r#"(setq r (entmake '((0 . "STYLE") (2 . "fresh") (70 . 0))))"#).unwrap();
    assert!(!s.lisp_var("R").is_nil());
    let block = |s: &Session, handle| match &s.doc().unwrap().entity(handle).unwrap().kind {
        EntityKind::Dimension(dm) => dm.block.clone(),
        _ => unreachable!(),
    };
    assert_eq!(block(&s, h), None, "the dimension using the new style's name is redrawn");
    assert_eq!(block(&s, h2).as_deref(), Some("*D1"), "one using another style keeps its geometry");
}

#[test]
fn entmake_style_duplicate_leaves_clean_drawing_unmodified() {
    let mut s = session();
    s.cmdline(r#"(progn (setq r (entmake '((0 . "STYLE") (2 . "Standard") (70 . 0)))) (setq m (getvar "DBMOD")))"#).unwrap();
    assert!(s.lisp_var("R").is_nil());
    assert_eq!(s.lisp_var("M").as_number(), Some(0.0));
    assert!(!s.state().unwrap().is_dirty());
}

/// The record `tblsearch` and `tblnext` give of a style holds what `entmake` reads, so a renamed
/// copy of it makes the same style (#4474).
#[test]
fn a_style_record_with_a_new_name_makes_the_same_style() {
    use cadcraft_engine::doc::TextStyle;
    let base = TextStyle { font: "romans.shx".into(), height: 2.5, width_factor: 0.8, ..TextStyle::default() };
    let styles = [
        TextStyle { name: "Plain".into(), ..base.clone() },
        TextStyle { name: "Tall".into(), vertical: true, big_font: "gbcbig.shx".into(), ..base.clone() },
        TextStyle { name: "Back".into(), backwards: true, oblique: 15f64.to_radians(), ..base.clone() },
        TextStyle { name: "Over".into(), upside_down: true, oblique: (-20f64).to_radians(), ..base.clone() },
        TextStyle { name: "Every".into(), vertical: true, backwards: true, upside_down: true, big_font: "bigfont.shx".into(), oblique: 0.3, ..base },
    ];
    let mut s = session();
    s.doc_mut().unwrap().text_styles.extend(styles.iter().cloned());
    // Every record of the table by name, as a routine that walks it with tblnext finds them.
    s.cmdline(r#"(setq walked nil r (tblnext "STYLE" T))"#).unwrap();
    s.cmdline(r#"(while r (setq walked (cons (cons (cdr (assoc 2 r)) r) walked) r (tblnext "STYLE")))"#).unwrap();
    for style in styles {
        let name = &style.name;
        for (record, copy) in [
            (format!(r#"(tblsearch "STYLE" "{name}")"#), format!("{name}Found")),
            (format!(r#"(cdr (assoc "{name}" walked))"#), format!("{name}Walked")),
        ] {
            s.cmdline(&format!(r#"(setq r {record})"#)).unwrap();
            s.cmdline(&format!(r#"(entmake (subst (cons 2 "{copy}") (assoc 2 r) r))"#)).unwrap();
            let made = s.doc().unwrap().text_style(&copy).cloned();
            assert_eq!(made, Some(TextStyle { name: copy, ..style.clone() }), "from {record}");
        }
    }
}

/// A style read from a file keeps its oblique angle as written; 345° is the slant of -15°, and
/// its record gives that slant within ±180° so `entmake` takes it. So does one that rounding puts
/// a hair past the ±85° limit (1885°).
#[test]
fn a_style_record_of_an_angle_past_a_half_turn_makes_the_same_slant() {
    use cadcraft_engine::doc::TextStyle;
    for (written, slant) in [(345.0_f64, -15.0_f64), (1885.0, 85.0), (-1885.0, -85.0)] {
        let mut s = session();
        s.doc_mut().unwrap().text_styles.push(TextStyle {
            name: "Slant".into(),
            font: "romans.shx".into(),
            oblique: written.to_radians(),
            ..TextStyle::default()
        });
        s.cmdline(r#"(setq r (tblsearch "STYLE" "Slant"))"#).unwrap();
        s.cmdline(r#"(entmake (subst (cons 2 "SlantCopy") (assoc 2 r) r))"#).unwrap();
        let made = s.doc().unwrap().text_style("SlantCopy").cloned().expect("the record makes a style");
        assert!((made.oblique - slant.to_radians()).abs() < 1e-12, "{written}: {}", made.oblique);
    }
}
