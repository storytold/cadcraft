//! An MTEXT's box (`entity_bounds`, which feeds the spatial index, picking and zoom extents) holds every
//! stroke the renderer draws for it when it has no wrap width, and is never grossly larger than the layout.

use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, MText, MTextColumns};
use cadcraft_fonts::{MTextParams, layout_mtext_with};
use cadcraft_geom::{Bounds2, Vec2, Vec3};

fn mtext(contents: &str, height: f64, attach: u8, line_spacing: f64, exact: bool, width: f64) -> MText {
    MText {
        insert: Vec3::new(0.0, 0.0, 0.0),
        height,
        width,
        attach,
        rotation: 0.0,
        style: "Standard".into(),
        contents: contents.into(),
        line_spacing,
        line_spacing_exact: exact,
        columns: None,
        background: None,
    }
}

fn the_box(t: &MText) -> Bounds2 {
    cadcraft_doc::entity_bounds(&Drawing::default(), &Entity::new(Handle(1), EntityKind::MText(t.clone())), 0)
}

/// What the renderer lays out for `t`: its strokes' box, and the layout's own box.
fn rendered(t: &MText) -> (Bounds2, Bounds2) {
    let mut p = MTextParams::new(Vec2::ZERO, t.height);
    p.attach = t.attach;
    p.width = t.width;
    p.rotation = t.rotation;
    p.line_spacing = t.line_spacing;
    p.line_spacing_exact = t.line_spacing_exact;
    let layout = layout_mtext_with(&t.contents, &p);
    (Bounds2::from_points(layout.strokes.iter().flatten().copied()), layout.bounds)
}

fn deep_groups() -> String {
    format!("{}\\H0.1x;}}mmmmmm{}", "{".repeat(257), "}".repeat(256))
}

/// Every no-wrap input: scaled, clamped, grouped, plain and mixed-height cases.
fn inputs() -> Vec<(&'static str, String)> {
    let fixed = [
        ("scaled up 2x", r"{\H2x;mmmmmm}"),
        ("scaled up 3x", r"{\H3x;mmmmmm}"),
        ("width 2x", r"{\W2x;mmmmmm}"),
        ("absolute huge", r"\H999999;mmmmmm"),
        ("absolute tiny", r"\H0.000001;mmmmmm"),
        ("short lines", r"\H0.1x;A\PA\PA"),
        ("tall second line", r"A\P\H1000x;A"),
        ("discarded spaces", r"\H999x; \H1;A"),
        ("trailing empty line", r"{\H0.001x;A\P}"),
        ("restored empty line", r"{\H0.1x;A}\P"),
        ("plain", "mmmmmm"),
        ("two lines", r"A\PB"),
        ("mixed heights", r"A\P\H2x;B\P\H0.5x;C\P{\H3x;DD}E"),
    ];
    let mut v: Vec<(&'static str, String)> = fixed.iter().map(|(n, s)| (*n, (*s).to_string())).collect();
    v.push(("257 groups deep", deep_groups()));
    v
}

/// Top-left and bottom-left attachment, both line-spacing values and styles, two base heights.
fn variants() -> Vec<(f64, u8, f64, bool)> {
    let mut v = Vec::new();
    for height in [1.0, 2.5] {
        for attach in [1u8, 7] {
            for spacing in [1.0, 2.0] {
                for exact in [false, true] {
                    v.push((height, attach, spacing, exact));
                }
            }
        }
    }
    v
}

fn describe(name: &str, t: &MText) -> String {
    let mut c = t.contents.clone();
    if c.len() > 60 {
        c = format!("{}... ({} chars)", &c[..30], c.len());
    }
    format!(
        "{name} {c:?} height {} attach {} rotation {:.4} spacing {} exact {}",
        t.height, t.attach, t.rotation, t.line_spacing, t.line_spacing_exact
    )
}

/// The box holds the ink, within 1e-6 of the ink's own size (no absolute floor; a zero-size ink is held
/// exactly). The renderer's strokes are in world coordinates, already turned by the MTEXT's rotation about
/// its insertion point, and `entity_bounds` boxes the same turned rectangle, so box and ink share one frame.
fn check_contains(name: &str, t: &MText, failures: &mut Vec<String>) {
    let (ink, _) = rendered(t);
    if ink.is_empty() {
        return;
    }
    let b = the_box(t);
    let tol = 1e-6 * ink.width().max(ink.height());
    let held = !b.is_empty() && b.min.x <= ink.min.x + tol && b.min.y <= ink.min.y + tol && b.max.x >= ink.max.x - tol && b.max.y >= ink.max.y - tol;
    if !held {
        failures.push(format!("{}\n    box {b:?}\n    ink {ink:?}", describe(name, t)));
    }
}

#[test]
fn a_no_wrap_mtext_box_holds_every_stroke_the_renderer_draws() {
    let mut failures = Vec::new();
    let mut count = 0;
    for (name, s) in inputs() {
        for (height, attach, spacing, exact) in variants() {
            count += 1;
            check_contains(name, &mtext(&s, height, attach, spacing, exact, 0.0), &mut failures);
        }
    }
    assert!(failures.is_empty(), "{} of {count} boxes miss ink:\n{}", failures.len(), failures.join("\n"));
}

/// Descenders and underline reach below the baseline; every attachment point, rotation 0 and 30 degrees,
/// both line-spacing values and styles.
#[test]
fn a_no_wrap_mtext_box_holds_descenders_and_underline() {
    let inputs = [("descenders", "gypqj"), ("underline", r"\LA"), ("mixed", r"Agy\P\Lpq")];
    let mut failures = Vec::new();
    let mut count = 0;
    for (name, s) in inputs {
        for height in [1.0, 2.5] {
            for attach in 1u8..=9 {
                for rotation in [0.0, 30f64.to_radians()] {
                    for spacing in [1.0, 2.0] {
                        for exact in [false, true] {
                            count += 1;
                            let t = MText { rotation, ..mtext(s, height, attach, spacing, exact, 0.0) };
                            check_contains(name, &t, &mut failures);
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} of {count} boxes miss ink:\n{}", failures.len(), failures.join("\n"));
}

/// Tall glyphs, overlines and stacked text reach above the line, and a stack's lower text below it: the
/// middle and bottom attachments, where the block's top is close to the ink.
#[test]
fn a_no_wrap_mtext_box_holds_overlines_and_stacks() {
    let inputs = [
        ("overline", r"\OA"),
        ("parentheses", "(A)"),
        ("capital with an acute", "\u{c9}"),
        ("capital with a circumflex", "\u{c2}"),
        ("stack", r"\S1/2;"),
        ("tolerance", r"\S+0.1^-0.1;"),
        ("stack descender", r"\S1/g;"),
        ("slanted stack", r"\S1#g;"),
        ("tolerance on the baseline", r"\A0;\S+0.1^-0.1;"),
        ("tolerance level with the text", r"\A2;\S+0.1^-g;"),
    ];
    let mut failures = Vec::new();
    let mut count = 0;
    for (name, s) in inputs {
        for height in [1.0, 2.5] {
            for attach in 4u8..=9 {
                for rotation in [0.0, 30f64.to_radians()] {
                    count += 1;
                    let t = MText { rotation, ..mtext(s, height, attach, 1.0, false, 0.0) };
                    check_contains(name, &t, &mut failures);
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} of {count} boxes miss ink:\n{}", failures.len(), failures.join("\n"));
}

/// Paragraph alignment in a column, indents and tab stops move a line away from where the width of its
/// shown characters alone would put it.
#[test]
fn an_mtext_box_holds_aligned_indented_and_tabbed_paragraphs() {
    let inputs = [
        ("centred in a column", r"\pxqc;TITLE", 20.0),
        ("right in a column", r"\pxqr;TITLE", 20.0),
        ("indent in a column", r"\pxi2;TITLE", 20.0),
        ("first-line indent", r"\pi1;\H0.1x;A", 0.0),
        ("left and right indents", r"\pxl3,r2;TITLE", 0.0),
        ("tab stop", "\\pxt8;A\tB", 0.0),
        ("default tab stop", "A\tB", 0.0),
        ("tabs past the last stop", "\\pxt2;A\t\t\tB", 0.0),
        ("a default line before a right one", r"A\P\pxqr;TITLE", 20.0),
        ("centred then left", r"\pxqc;TITLE\P\pxql;B", 20.0),
        ("right with a right indent", r"\pxr5,qr;TITLE", 20.0),
        ("justified single word", r"\pxqj;TITLE", 20.0),
        ("distributed words", r"\pxqd;A B", 20.0),
        ("oblique, right in a column", r"\pxqr;\Q45;TITLE", 20.0),
    ];
    let mut failures = Vec::new();
    let mut count = 0;
    for (name, s, width) in inputs {
        for height in [1.0, 2.5] {
            for attach in 1u8..=9 {
                count += 1;
                check_contains(name, &mtext(s, height, attach, 1.0, false, width), &mut failures);
            }
        }
    }
    assert!(failures.is_empty(), "{} of {count} boxes miss ink:\n{}", failures.len(), failures.join("\n"));
}

/// Where an estimate once ran far past the layout, the box is at most twice the layout's height.
#[test]
fn a_no_wrap_mtext_box_is_not_grossly_taller_than_the_layout() {
    let mut failures = Vec::new();
    for (name, s) in [("discarded spaces", r"\H999x; \H1;A"), ("trailing empty line", r"{\H0.001x;A\P}")] {
        for (height, attach, spacing, exact) in variants() {
            let t = mtext(s, height, attach, spacing, exact, 0.0);
            let (_, layout) = rendered(&t);
            let b = the_box(&t);
            if b.height() > 2.0 * layout.height() {
                failures.push(format!("{}\n    box height {} against layout height {}", describe(name, &t), b.height(), layout.height()));
            }
        }
    }
    assert!(failures.is_empty(), "{} boxes too tall:\n{}", failures.len(), failures.join("\n"));
}

/// A wrapped MTEXT is never boxed shorter than one plain-height line per shown line:
/// base height * 1.66 * the shown lines, whatever the inline codes. At height 1:
///   `\H0.1x;A A A A A A` at width 0.2 is one shown line: 1.66.
///   `A A A A A A` at width 0.2 is one shown line: 1.66.
///   `AAA\PBBB` at width 0.5 is two shown lines: 3.32.
#[test]
fn a_wrapped_mtext_box_is_no_shorter_than_its_shown_lines() {
    let cases = [(r"\H0.1x;A A A A A A", 0.2, 1.66), ("A A A A A A", 0.2, 1.66), (r"AAA\PBBB", 0.5, 3.32)];
    for (s, width, floor) in cases {
        for attach in [1u8, 7] {
            let b = the_box(&mtext(s, 1.0, attach, 1.0, false, width));
            assert!(b.height() >= floor - 1e-9, "{s:?} width {width} attach {attach}: box height {} is under {floor}", b.height());
        }
    }
}

/// Marks that no character stands for (decorated non-breaking spaces, a stack's bar or slash), a
/// stack's room that no width factor narrows, oblique ink, and formats past the renderer's limit.
#[test]
fn a_no_wrap_mtext_box_holds_lines_without_characters_leaning_ink_and_ignored_formats() {
    let spent = format!("{}\\H0.001x;A", "\\C1;".repeat(100_000));
    let inputs = [
        ("underlined non-breaking space", r"\L\~\l"),
        ("overlined non-breaking space", r"{\O\~}"),
        ("underlined non-breaking space in a group", "{\\L\u{a0}}"),
        ("bare stack bar", r"\S/;"),
        ("bare slanted stack", r"\S#;"),
        ("empty stack", r"\S;"),
        ("narrow fraction", r"\W0.02;\S1/2;"),
        ("narrow slanted stack", r"\W0.02;\S1#2;"),
        ("leaning right", r"\Q80;\H0.1x;A"),
        ("leaning left", r"\Q-80;\H0.1x;A"),
        ("leaning underlined descenders", r"\Q80;\Lgypq"),
        ("formats past the limit", spent.as_str()),
    ];
    let mut failures = Vec::new();
    let mut count = 0;
    for (name, s) in inputs {
        for attach in [1u8, 3, 5, 7] {
            count += 1;
            let t = mtext(s, 1.0, attach, 1.0, false, 0.0);
            assert!(!rendered(&t).0.is_empty(), "{name} draws something");
            check_contains(name, &t, &mut failures);
        }
    }
    assert!(failures.is_empty(), "{} of {count} boxes miss ink:\n{}", failures.len(), failures.join("\n"));
}

/// A drawing whose Standard text style has this width factor and obliquing (degrees).
fn styled(width_factor: f64, oblique: f64) -> Drawing {
    let mut d = Drawing::default();
    let style = d.text_styles.iter_mut().find(|s| s.name == "Standard").expect("a Standard style");
    (style.width_factor, style.oblique) = (width_factor, oblique.to_radians());
    d
}

/// The strokes' box as the drawing `d` draws `t`, held by the box `d` gives it.
fn check_contains_in(d: &Drawing, name: &str, t: &MText, failures: &mut Vec<String>) {
    let ink = Bounds2::from_points(cadcraft_engine::render::layout_mtext_entity(d, t).strokes.into_iter().flatten());
    assert!(!ink.is_empty(), "{name} draws something");
    let b = cadcraft_doc::entity_bounds(d, &Entity::new(Handle(1), EntityKind::MText(t.clone())), 0);
    let tol = 1e-6 * ink.width().max(ink.height());
    if b.min.x > ink.min.x + tol || b.min.y > ink.min.y + tol || b.max.x < ink.max.x - tol || b.max.y < ink.max.y - tol {
        failures.push(format!("{}\n    box {b:?}\n    ink {ink:?}", describe(name, t)));
    }
}

/// The text style's width factor and obliquing, and inline codes that replace them.
#[test]
fn an_mtext_box_holds_text_of_a_wide_or_oblique_style() {
    let inputs = [
        ("plain", "mmmmmm", 0.0),
        ("wide characters", "\u{6f22}\u{5b57}", 0.0),
        ("two lines", r"mmm\Pmmmmmm", 0.0),
        ("inline width relative to the style's", r"\W1.5x;mmmmmm", 0.0),
        ("inline width for the style's", r"\W1;mmmmmm", 0.0),
        ("upright after the style's slant", r"\Q0;mmmmmm", 0.0),
        ("right in a column", r"\pxqr;mmm", 40.0),
    ];
    let mut failures = Vec::new();
    for (factor, oblique) in [(2.0, 0.0), (0.5, 0.0), (1.0, 30.0), (1.0, -30.0), (2.0, 45.0)] {
        let d = styled(factor, oblique);
        for (name, s, width) in inputs {
            for attach in 1u8..=9 {
                check_contains_in(&d, &format!("{name}, style {factor} {oblique}"), &mtext(s, 1.0, attach, 1.0, false, width), &mut failures);
            }
        }
    }
    assert!(failures.is_empty(), "{} boxes miss ink:\n{}", failures.len(), failures.join("\n"));
}

/// `\T` tracking spreads the characters after it, up to the renderer's limit.
#[test]
fn an_mtext_box_holds_tracked_text() {
    let inputs = [
        ("tracked", r"\T3;mmmmmm"),
        ("tracked with spaces", r"\T3;m m m m"),
        ("relative in a group", r"\T2;mm{\T1.5x;mmmm}mm"),
        ("past the limit", r"\T50;mmmmmm"),
        ("closer together", r"\T0.75;mmmmmm"),
        ("wide characters", "\\T2;\u{6f22}\u{5b57}"),
        ("with a width factor", r"\W2;\T2;mmmm"),
    ];
    let mut failures = Vec::new();
    for (name, s) in inputs {
        for attach in 1u8..=9 {
            check_contains(name, &mtext(s, 1.0, attach, 1.0, false, 0.0), &mut failures);
        }
    }
    assert!(failures.is_empty(), "{} boxes miss ink:\n{}", failures.len(), failures.join("\n"));
}

/// The lines a wrap width breaks a paragraph into are in the box, and it is not grossly taller than several of them.
#[test]
fn a_wrapped_mtext_box_holds_the_lines_made_by_wrapping() {
    let note = "All dimensions are in millimetres unless noted; the contractor checks every wall, door and window on site before ordering.";
    let inputs = [
        ("right", r"\pxqr;AB CD EF GH".to_string()),
        ("prose", note.to_string()),
        ("capitals and numbers", note.to_uppercase() + " DN 100, 2.5%, +3.20"),
        ("two paragraphs", format!("{note}\\P{note}")),
        ("a tall word", format!("{note} {{\\H3x;tall}} {note}")),
        ("a hanging list", format!("\\pxi-4,l4,t4;1.\t{note}\\P2.\t{note}")),
        ("indented", format!("\\pxi3,l2,r2;{note}")),
        ("tabs", note.replace(' ', "\t")),
        ("tracked and wide", format!("\\W1.5;\\T1.5;{note}")),
        ("stacks", r"\S1/2; ".repeat(20)),
        ("last word sinks", format!(r"{note} \S1/g;")),
        ("many widest letters", "mmm mm mmmm ".repeat(8)),
        ("bare slashes", r"\S/; ".repeat(40)),
        ("tracked stacks", format!("\\T3;{}", r"\S1/2; ".repeat(40))),
        ("narrow words", r"{\W0.1;A} ".repeat(30)),
        ("indent given last", format!("{note} \\pxr3;")),
        ("indent out of range", format!("\\pxr3;\\pxr99999;{note}")),
        ("cleared stops", format!("\\pxt50;A\\P\\pxtz;{}", note.replace(' ', "\t"))),
        ("a stop past the column", format!("\\pxt2,70;{}", "A\t".repeat(12))),
        ("an indent after a stop that can't be read", format!("\\pxt2,-,r3;{}", "A ".repeat(12))),
    ];
    let mut failures = Vec::new();
    for (name, s) in &inputs {
        for width in [6.0, 20.0, 55.0] {
            for attach in 1u8..=9 {
                for exact in [false, true] {
                    let t = mtext(s, 1.0, attach, 1.0, exact, width);
                    check_contains(name, &t, &mut failures);
                    let (b, (_, layout)) = (the_box(&t), rendered(&t));
                    if layout.height() > 5.0 && b.height() > 1.8 * layout.height() {
                        failures.push(format!("{} width {width}\n    box height {} against {}", describe(name, &t), b.height(), layout.height()));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} boxes:\n{}", failures.len(), failures.join("\n"));
}

/// Where the words nearly fill the column, the box may count a break the text does not have: tall or
/// deep words then share a line, or come sooner, than it counts.
#[test]
fn a_wrapped_mtext_box_holds_tall_words_that_wrap_later_than_counted() {
    let inputs = [
        r"a {\H10x;B}",
        r"a {\H3x;\OA}",
        r"{\H3x;g} l",
        r"\A2;\S1^g; l",
        r"a a a a a a a a {\H6x;Bg} a a a",
        r"a a a a a a a a\P{\H6x;\OBg}\Pa a a a a a a a",
        r"A A {\H10x;\W0.1;A} {\H10x;\W0.1;A} A A A A {\H10x;\W0.1;A} {\H10x;\W0.1;A} A A",
        r"A A\PA A {\H10x;\W0.1;A} {\H8x;\W0.1;A} A A A {\H4x;\W0.2;A} {\H10x;\W0.1;A} {\H10x;\W0.1;A} A A",
        "b {\\H20x;A}\t",
    ];
    let mut failures = Vec::new();
    for s in inputs {
        for width in (2..60).map(|w| f64::from(w) / 4.0) {
            for attach in [1, 4, 7] {
                for (spacing, exact) in [(1.0, false), (1.0, true), (0.25, false), (0.25, true)] {
                    check_contains("tall", &mtext(s, 1.0, attach, spacing, exact, width), &mut failures);
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} boxes:\n{}", failures.len(), failures.join("\n"));
}

/// A tab past the column starts an empty line, as tall as the text before the tab and not as the
/// tallest of the paragraph.
#[test]
fn an_empty_line_after_a_tab_adds_little_to_a_wrapped_mtext_box() {
    let height = |s: &str| the_box(&mtext(s, 1.0, 1, 1.0, false, 1.0)).height();
    let (plain, tabbed) = (height(r"{\H100x;A}b"), height("{\\H100x;A}b\t"));
    assert!(tabbed - plain < 10.0, "{plain} without the tab, {tabbed} with it");
}

/// A tab moves the text on, but the line stays as tall as its characters.
#[test]
fn a_tall_tab_does_not_make_an_mtext_box_taller() {
    for width in [0.0, 30.0] {
        for (tabbed, plain) in [("A\\H10x;\t", "A"), ("A{\\H10x;\t}B", "A B"), ("{\\H10x;\t}A", "A")] {
            let height = |s: &str| the_box(&mtext(s, 1.0, 1, 1.0, false, width)).height();
            let (with, without) = (height(tabbed), height(plain));
            assert!(with < without + 1.0, "{tabbed:?} in {width}: {with} tall, {without} without the tab");
        }
    }
}

/// Lines break only between words, so a word wider than its column is drawn past it: to the side, or
/// sides, that the attachment or the paragraph's alignment leaves free.
#[test]
fn an_mtext_box_holds_a_word_wider_than_its_column() {
    let inputs = [
        ("one word", "mmmmmmmmmm"),
        ("a long word among short ones", "a mmmmmmmmmm b"),
        ("right", r"\pxqr;mmmmmmmmmm"),
        ("centred", r"\pxqc;mmmmmmmmmm"),
        ("centred, then left", r"\pxqc;mmmmmmmmmm\P\pxql;mmmmmmmm"),
        ("a word of two heights", r"mmmm\H2x;mmmm"),
        ("indented", r"\pi2;mmmmmmmmmm"),
        ("tracked", r"\T2;mmmmmm"),
        ("with a stack", r"mmmmmm\S1/2;"),
        ("after a tab", "\tA"),
        ("after tabs and a space", "\t \t\tA"),
        ("after tabs that start a new line", "m\t\t\t\tmm"),
    ];
    let mut failures = Vec::new();
    for (name, s) in inputs {
        for attach in 1u8..=9 {
            for width in [0.5, 4.0] {
                let t = mtext(s, 1.0, attach, 1.0, false, width);
                check_contains(name, &t, &mut failures);
            }
        }
    }
    assert!(failures.is_empty(), "{} boxes miss ink:\n{}", failures.len(), failures.join("\n"));
}

/// The same past the first or the last of an MTEXT's columns.
#[test]
fn an_mtext_box_holds_a_word_wider_than_its_columns() {
    let inputs = ["mmmmmmmmmm", r"\pxqr;mmmmmmmmmm", r"\pxqc;mmmmmmmmmm\Pmm", "\tmmm"];
    let mut failures = Vec::new();
    for s in inputs {
        for attach in 1u8..=9 {
            for count in [1, 2] {
                let columns = Some(MTextColumns { count, gutter: 1.0, height: 10.0, ..Default::default() });
                let t = MText { columns, ..mtext(s, 1.0, attach, 1.0, false, 4.0) };
                check_contains_in(&Drawing::default(), &format!("{count} columns"), &t, &mut failures);
            }
        }
    }
    assert!(failures.is_empty(), "{} boxes miss ink:\n{}", failures.len(), failures.join("\n"));
}

/// A long word widens the box to itself, not to the whole paragraph the column wraps.
#[test]
fn a_long_word_does_not_widen_the_box_to_the_unwrapped_text() {
    let words = "mmmmmmmmmm mm mm mm mm mm mm mm mm mm mm";
    let wrapped = the_box(&mtext(words, 1.0, 1, 1.0, false, 4.0));
    let word = the_box(&mtext("mmmmmmmmmm", 1.0, 1, 1.0, false, 0.0));
    assert!((wrapped.width() - word.width()).abs() < 1e-9, "{} against the word's {}", wrapped.width(), word.width());
}

/// Dynamic columns can outgrow the stored count (1 by default in JSON, 2 in the interactive
/// command). The box covers the layout in both axes without adding many extra columns (#5173).
#[test]
fn an_mtext_box_holds_the_dynamic_columns_its_text_needs() {
    let words = |word: &str, n: usize| format!("{word} ").repeat(n);
    let inputs = [
        ("one paragraph", words("word", 60)),
        ("paragraphs", r"one\Ptwo\Pthree\Pfour\Pfive\Psix\Pseven\Peight\Pnine".to_string()),
        ("column breaks", r"one\Ntwo\Nthree\Nfour".to_string()),
        ("tall words", format!("{}{}{}", words("one", 9), words(r"{\H2x;two}", 3), words("six", 30))),
        ("tall paragraphs", format!(r"{{\H1.5x;Head}}\P{}\P{{\H1.5x;Head}}\P{}", words("one", 20), words("two", 20))),
        ("line spacing", format!(r"\pxsm2;{}", words("one", 40))),
        ("space between paragraphs", r"\pxb2,a1;one\Ptwo\Pthree\Pfour\Pfive\Psix".to_string()),
    ];
    let heights = [(true, vec![]), (false, vec![4.0, 12.0, 6.0])];
    let mut failures = Vec::new();
    for (name, s) in &inputs {
        for (auto_height, heights) in &heights {
            for attach in 1u8..=9 {
                for flow_reversed in [false, true] {
                    let columns = MTextColumns {
                        kind: cadcraft_doc::MTextColumnType::Dynamic,
                        count: 1,
                        gutter: 2.0,
                        height: 9.0,
                        auto_height: *auto_height,
                        heights: heights.clone(),
                        flow_reversed,
                    };
                    let t = MText { columns: Some(columns), ..mtext(s, 1.0, attach, 1.0, false, 10.0) };
                    let d = Drawing::default();
                    let laid = cadcraft_render::layout_mtext_entity(&d, &t).bounds;
                    let b = the_box(&t);
                    if !b.expand(1e-6).contains_box(&laid) {
                        failures.push(format!("{name}, attach {attach}, heights {heights:?}: box {b:?} misses columns {laid:?}"));
                    }
                    if b.width() > laid.width() * 1.5 + 12.0 {
                        failures.push(format!("{name}, heights {heights:?}: box {} wide, columns {}", b.width(), laid.width()));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} boxes:\n{}", failures.len(), failures.join("\n"));
}

/// A count from the total width and a default count with one tall heading. With a word per
/// line the only extra width should be for the word overhanging the column. When several words
/// share a line, allow for them to wrap differently in the estimate.
#[test]
fn dynamic_columns_do_not_double_the_drawn_width() {
    let heading = |len, n| format!(r"{{\H2x;AAA}} \H0.1x;{}", format!("{} ", "A".repeat(len)).repeat(n));
    let inputs = [
        ("accents", "ééééé ".repeat(40), 4, 10.0, 9.0, 1),
        ("heading", heading(60, 60), 2, 5.0, 3.0, 1),
        ("heading with paired words", heading(23, 120), 2, 5.0, 3.0, 3),
    ];
    let mut failures = Vec::new();
    for (name, text, count, width, height, limit) in inputs {
        let columns = MTextColumns {
            kind: cadcraft_doc::MTextColumnType::Dynamic,
            count,
            gutter: 2.0,
            height,
            auto_height: true,
            heights: vec![],
            flow_reversed: false,
        };
        let t = MText { columns: Some(columns), ..mtext(&text, 1.0, 1, 1.0, false, width) };
        let layout = cadcraft_render::layout_mtext_entity(&Drawing::default(), &t);
        let b = the_box(&t);
        if !b.expand(1e-6).contains_box(&layout.bounds) || b.width() >= layout.bounds.width() + f64::from(limit) * (width + 2.0) {
            failures.push(format!("{name}: box {} wide, layout {} in {} columns", b.width(), layout.bounds.width(), layout.column_bounds.len()));
        }
    }
    // The stroke font can draw these letters from a wider fallback font.
    for word in ["МММММ ", "ΩΩΩΩΩ "] {
        let columns = MTextColumns {
            kind: cadcraft_doc::MTextColumnType::Dynamic,
            count: 1,
            gutter: 2.0,
            height: 9.0,
            auto_height: true,
            ..Default::default()
        };
        let t = MText { columns: Some(columns), ..mtext(&word.repeat(40), 1.0, 1, 1.0, false, 10.8) };
        let laid = cadcraft_render::layout_mtext_entity(&Drawing::default(), &t).bounds;
        let b = the_box(&t);
        if !b.expand(1e-6).contains_box(&laid) {
            failures.push(format!("{word}: box {b:?} misses columns {laid:?}"));
        }
    }

    // Without a height limit the same wrapped lines set the height as in a static column.
    let unbounded = |kind| {
        let columns = MTextColumns { kind, count: 1, height: 0.0, ..Default::default() };
        MText { columns: Some(columns), ..mtext(&"ééééé ".repeat(40), 1.0, 1, 1.0, false, 10.0) }
    };
    let mut t = unbounded(cadcraft_doc::MTextColumnType::Dynamic);
    let b = the_box(&t);
    let fixed = the_box(&unbounded(cadcraft_doc::MTextColumnType::Static));
    assert!((b.height() - fixed.height()).abs() < 1e-6, "{b:?} against {fixed:?}");
    t.contents.push_str(r"\Nnext");
    assert!(the_box(&t).width() > b.width());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
