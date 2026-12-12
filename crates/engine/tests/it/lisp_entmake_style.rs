//! `entmake` of a STYLE list adds a text style, as AutoCAD does (#3130).

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};

fn session() -> Session {
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    Session::new()
}

const MAKE: &str = r#"(setq r (entmake '((0 . "STYLE") (100 . "AcDbSymbolTableRecord") (100 . "AcDbTextStyleTableRecord")
    (2 . "MyStyle") (70 . 0) (40 . 2.5) (41 . 0.8) (50 . 0.2617993877991494) (71 . 2) (42 . 2.5) (3 . "arial.ttf") (4 . ""))))"#;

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
fn entmake_style_duplicate_leaves_clean_drawing_unmodified() {
    let mut s = session();
    s.cmdline(r#"(progn (setq r (entmake '((0 . "STYLE") (2 . "Standard") (70 . 0)))) (setq m (getvar "DBMOD")))"#).unwrap();
    assert!(s.lisp_var("R").is_nil());
    assert_eq!(s.lisp_var("M").as_number(), Some(0.0));
    assert!(!s.state().unwrap().is_dirty());
}
