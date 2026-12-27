//! The height of TrueType text: a text's height is the top of its face's "A" outline (#4123).
//! The faces are built in code (`support/sfnt.rs`), each with different heights for the "A", the
//! "H" and the `OS/2` cap height, so each test shows which one the text follows.

use std::sync::Arc;

use cadcraft_fonts::ttf::{self, Face};

#[path = "support/sfnt.rs"]
mod sfnt;

/// The text height every test sets: a glyph whose top is the face's cap height is 100 high.
const HEIGHT: f64 = 100.0;

/// A rectangle drawn clockwise, as the outer contour of a `TrueType` glyph is.
fn rect(top: i16) -> Vec<(i16, i16)> {
    vec![(0, 0), (0, top), (500, top), (500, 0)]
}

/// A triangle (an "A" without its bar) reaching `top`.
fn triangle(top: i16) -> Vec<(i16, i16)> {
    vec![(0, 0), (250, top), (500, 0)]
}

/// Three collinear points at height `y`: a contour that encloses no area.
fn hairline(y: i16) -> Vec<(i16, i16)> {
    vec![(100, y), (200, y), (300, y)]
}

/// A face with one glyph per `(character, contours)` entry, and `cap` as its `OS/2` cap height.
fn face(glyphs: &[(char, Vec<Vec<(i16, i16)>>)], cap: Option<u16>) -> Face {
    let mut all = vec![sfnt::notdef()];
    let mut cmap = Vec::new();
    for (i, (c, contours)) in glyphs.iter().enumerate() {
        all.push(sfnt::glyph(contours));
        cmap.push((*c as u16, *c as u16, (i as i16 + 1) - *c as i16));
    }
    let font =
        sfnt::Sfnt { glyphs: &all, cmap: &cmap, advance: 600, lsb: 0, metrics: all.len(), fs_type: 0, ink_box: [0, 0, 600, 1000], family: None };
    Face::new(Arc::new(sfnt::bytes_with_cap_height(&font, cap)), 0).expect("the synthetic face parses")
}

/// The top of the highest contour of `c` that spans some height (a hairline has none), when the
/// text is `HEIGHT` high.
fn drawn_top(face: &Face, c: char) -> f64 {
    let run = ttf::layout_line(face, &c.to_string(), HEIGHT, 1.0, 0.0).expect("the line is laid out");
    run.strokes
        .iter()
        .filter(|s| s.iter().any(|p| p.y != s[0].y))
        .flatten()
        .map(|p| p.y)
        .reduce(f64::max)
        .unwrap_or_else(|| panic!("{c} draws a contour with height"))
}

fn assert_near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 0.05, "{what}: {got} should be {want}");
}

/// TEXT and MTEXT both set glyphs through `shape`, and the plot and export paths take those
/// outlines: with the "A" at 700, the "H" at 800 and the `OS/2` cap height at 650, a text of
/// height 100 has its "A" 100 high and its "H" 800/700 of that.
#[test]
fn text_height_is_the_top_of_the_a_outline() {
    let f = face(&[('A', vec![triangle(700)]), ('H', vec![rect(800)])], Some(650));
    assert_near(drawn_top(&f, 'A'), 100.0, "the A");
    assert_near(drawn_top(&f, 'H'), 800.0 / 700.0 * 100.0, "the H");
    // Text laid out through the other entry points sizes the same way: the width is advance over
    // cap height (600 units per glyph), and a descent is read against the same cap height.
    let w = ttf::width(&f, "A", HEIGHT, 1.0).expect("width");
    assert_near(w, 600.0 / 700.0 * 100.0, "the advance of A");
    let d = ttf::descent_ratio(&f).expect("descent");
    assert_near(d * 700.0, 200.0, "descent over cap height");
}

/// A contour that encloses no area above the "A" is not its top: the height follows the
/// outline that has area.
#[test]
fn a_contour_without_area_above_the_a_is_ignored() {
    let f = face(&[('A', vec![triangle(700), hairline(900)])], Some(650));
    assert_near(drawn_top(&f, 'A'), 100.0, "the A");
    // The hairline is drawn, and scaled with everything else.
    let run = ttf::layout_line(&f, "A", HEIGHT, 1.0, 0.0).expect("run");
    let top = run.strokes.iter().flatten().map(|p| p.y).reduce(f64::max).expect("points");
    assert_near(top, 900.0 / 700.0 * 100.0, "the hairline's top");
}

/// An "A" that is only such a contour has no top to follow: the `OS/2` cap height is used.
#[test]
fn an_a_without_any_area_falls_back_to_the_os2_cap_height() {
    let f = face(&[('A', vec![hairline(900)]), ('H', vec![rect(800)])], Some(650));
    assert_near(drawn_top(&f, 'H'), 800.0 / 650.0 * 100.0, "the H");
}

/// A face with no "A" keeps the old chain: the `OS/2` cap height, ...
#[test]
fn a_face_without_an_a_follows_the_os2_cap_height() {
    let f = face(&[('H', vec![rect(800)])], Some(650));
    assert_near(drawn_top(&f, 'H'), 800.0 / 650.0 * 100.0, "the H");
}

/// ... then the height of its "H" when the face has no cap height, ...
#[test]
fn a_face_with_neither_an_a_nor_a_cap_height_follows_the_h() {
    let f = face(&[('H', vec![rect(800)]), ('X', vec![rect(500)])], None);
    assert_near(drawn_top(&f, 'H'), 100.0, "the H");
    assert_near(drawn_top(&f, 'X'), 500.0 / 800.0 * 100.0, "the X");
}

/// ... then 0.72 of the ascent (800 units here) when it has no "H" either.
#[test]
fn a_face_with_no_capitals_follows_the_ascent() {
    let f = face(&[('X', vec![rect(500)])], None);
    assert_near(drawn_top(&f, 'X'), 500.0 / (0.72 * 800.0) * 100.0, "the X");
}

/// A thin contour above the "A" that does enclose some area is part of the letter: the height
/// follows it (the area test is not a height test).
#[test]
fn a_thin_contour_with_area_above_the_a_counts() {
    // 200 wide and 1 high: an area of 200 square units, well above a degenerate path's none.
    let thin = vec![(100, 900), (100, 901), (300, 901), (300, 900)];
    let f = face(&[('A', vec![triangle(700), thin])], Some(650));
    // The thin contour is the highest drawn point, and it is the text height.
    assert_near(drawn_top(&f, 'A'), 100.0, "the top of the A with its thin contour");
}

/// The descent is read against the same cap height the glyphs are scaled by, even when the "A" is
/// so short that the ratio reaches 2: a bottom-justified text must not fall back to a third of
/// its height while its glyphs follow the measured "A".
#[test]
fn a_short_a_keeps_the_descent_on_the_glyph_scale() {
    // The face's descent is 200 units: an "A" 100 high makes the ratio exactly 2, one 90 high more.
    for top in [100, 90] {
        let f = face(&[('A', vec![rect(top)])], Some(650));
        let d = ttf::descent_ratio(&f).expect("a valid descent is not rejected for a short A");
        assert_near(d * f64::from(top), 200.0, "descent over the cap height");
    }
}
