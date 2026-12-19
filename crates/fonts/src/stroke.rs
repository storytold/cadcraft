//! "CADCraft Stroke": a single-stroke drafting font on a small grid, derived
//! from the Hershey Simplex vector font under the Hershey use notice
//! (acknowledgements below), taken from the published Hershey tables in the
//! p5-hershey-js project (data file `p5.hershey.data.js` at commit
//! 3551499e6ee5; MIT-licensed code), as recommended in the #4054 review.
//! Acknowledgements, distributed with this data per the Hershey use notice:
//! "The Hershey Fonts were originally created by Dr. A. V. Hershey while
//! working at the U. S. National Bureau of Standards." "The format of the
//! Font data in this distribution was originally created by James Hurt
//! Cognition, Inc. 900 Technology Park Drive Billerica, MA 01821
//! (mit-eddie!ci-dandelion!hurt)." Terms:
//! https://fedoraproject.org/wiki/Licensing/HersheyFontLicense — the data may
//! be converted into any format except the NTIS format; this table is such a
//! conversion into this codebase's grid encoding. Transform: Hershey machine
//! coordinates (y down, baseline y=9, cap height 21 units) map to this grid by
//! (x - xmin)/5 horizontally (a 0.7 horizontal condense, so no advance exceeds
//! the cap height) and (9 - y) * 6/21 vertically (cap height 6, x-height 4,
//! deepest descender -2), rounded half-up to integers; advances are
//! (xmax - xmin)/5 to two decimals; points that rounding collapses onto their
//! predecessor are dropped, except dot strokes collapsed to a single point,
//! which are kept as two-point strokes so the dot still draws. The degree sign
//! and bullet are scaled Hershey 'o'; ± is Hershey '+' over '-'; Ø/ø/⌀/∅ are
//! Hershey O/o with Hershey '/' mapped onto the letter's ink box; Latin-1
//! diacritics are the Hershey base letter plus a scaled Hershey accent glyph
//! (` ' ^ ~ ", a scaled 'o' ring, or a flipped ',' cedilla), the grave/acute
//! marks being two-point slants near the base letter's centre (grave
//! down-right, acute down-left), and the i-family composed on a dotless stem
//! so no dot sits between stem and accent. The Latin-1 symbols and ÆÐÞßæðþ carried over
//! from main's table are likewise composed here from Hershey glyphs (scaled,
//! flipped or overlaid as their shapes suggest; µ is the Hershey Greek mu).
//! No Autodesk font files, glyph data or code are included; the previous
//! measurement-derived table was removed here.
//!
//! Each glyph is `(width, strokes)`. A stroke is a run of points; each point is two characters:
//! an x decimal digit (this table reaches 5) and a y letter where `a` = -2, `c` = 0 (baseline),
//! `g` = 4 (x-height), `i` = 6 (cap height). Strokes are separated by spaces.

pub(crate) const CAP: f64 = 6.0;
pub(crate) const GAP: f64 = 1.6;

// List bullet: a small crossed diamond at mid x-height.
#[expect(clippy::too_many_lines, reason = "The stroke font is one static glyph table; splitting it would obscure the character-to-outline mapping.")]
pub(crate) fn glyph(c: char) -> Option<(f64, &'static str)> {
    Some(match c {
        ' ' => (3.2, ""),
        'A' => (3.6, "2i0c 2i3c 1e3e"),
        'B' => (4.2, "1i1c 1i3i3h4h4g3g3f 1f3f4e4d3d3c1c"),
        'C' => (4.2, "4h3h3i2i1i1h1g1e1d1c2c3c3d4d"),
        'D' => (4.2, "1i1c 1i2i3i3h4g4e3d3c2c1c"),
        'E' => (3.8, "1i1c 1i3i 1f2f 1c3c"),
        'F' => (3.6, "1i1c 1i3i 1f2f"),
        'G' => (4.2, "4h3h3i2i1i1h1g1e1d1c2c3c3d4d4e 3e4e"),
        'H' => (4.4, "1i1c 4i4c 1f4f"),
        'I' => (1.6, "1i1c"),
        'J' => (3.2, "2i2d2c1c1d0d0e"),
        'K' => (4.2, "1i1c 4i1e 2f4c"),
        'L' => (3.4, "1i1c 1c3c"),
        'M' => (4.8, "1i1c 1i2c 4i2c 4i4c"),
        'N' => (4.4, "1i1c 1i4c 4i4c"),
        'O' => (4.4, "2i1i1h1g1e1d1c2c3c3d4d4e4g4h3h3i2i"),
        'P' => (4.2, "1i1c 1i3i3h4h4g3f1f"),
        'Q' => (4.4, "2i1i1h1g1e1d1c2c3c3d4d4e4g4h3h3i2i 2d4b"),
        'R' => (4.2, "1i1c 1i3i3h4h4g3g3f1f 2f4c"),
        'S' => (4.0, "3h3i2i1i1h1g1f3f3e3d3c2c1c1d"),
        'T' => (3.2, "2i2c 0i3i"),
        'U' => (4.4, "1i1e1d1c2c3c3d4e4i"),
        'V' => (3.6, "0i2c 3i2c"),
        'W' => (4.8, "0i1c 2i1c 2i3c 4i3c"),
        'X' => (4.0, "1i3c 3i1c"),
        'Y' => (3.6, "0i2f2c 3i2f"),
        'Z' => (4.0, "3i1c 1i3i 1c3c"),
        '0' => (4.0, "2i1i1h1f1d1c2c3c3d3f3h3i2i"),
        '1' => (4.0, "1h2h2i2c"),
        '2' => (4.0, "1h1i2i3i3h3g3f1c3c"),
        '3' => (4.0, "1i3i2g3g3f3e3d3c2c1c1d"),
        '4' => (4.0, "3i1e4e 3i3c"),
        '5' => (4.0, "3i1i1f1g2g3g3f3e3d3c2c1c1d"),
        '6' => (4.0, "3h3i2i1i1h1f1e1d1c2c3c3d3e3f2g1f1e"),
        '7' => (4.0, "3i1c 1i3i"),
        '8' => (4.0, "2i1i1h1g2f3f3e3d3c2c1c1d1e1f2f3g3h3i2i"),
        '9' => (4.0, "3g3f2e1f1g1h1i2i3i3h3g3f3d3c2c1c1d"),
        'a' => (3.8, "3g3c 3f3g2g1g1f1e1d1c2c3c3d"),
        'b' => (3.8, "1i1c 1f1g2g3g3f3e3d3c2c1c1d"),
        'c' => (3.6, "3f3g2g1g1f1e1d1c2c3c3d"),
        'd' => (3.8, "3i3c 3f3g2g1g1f1e1d1c2c3c3d"),
        'e' => (3.6, "1e3e3f3g2g1g1f1e1d1c2c3c3d"),
        'f' => (2.4, "2i1i1h1c 0g2g"),
        'g' => (3.8, "3g3b3a2a1a 3f3g2g1g1f1e1d1c2c3c3d"),
        'h' => (3.8, "1i1c 1f1g2g3g3f3c"),
        'i' => (1.6, "1i1h 1g1c"),
        'j' => (2.0, "1i1h 1g1b1a0a"),
        'k' => (3.4, "1i1c 3g1d 2e3c"),
        'l' => (1.6, "1i1c"),
        'm' => (6.0, "1g1c 1f1g2g3g3f3c 3f4g5g5f5c"),
        'n' => (3.8, "1g1c 1f1g2g3g3f3c"),
        'o' => (3.8, "2g1g1f1e1d1c2c3c3d3e3f3g2g"),
        'p' => (3.8, "1g1a 1f1g2g3g3f3e3d3c2c1c1d"),
        'q' => (3.8, "3g3a 3f3g2g1g1f1e1d1c2c3c3d"),
        'r' => (2.6, "1g1c 1e1f1g2g"),
        's' => (3.4, "3f3g2g1g1f1e2e3e3d3c2c1c1d"),
        't' => (2.4, "1i1d1c2c 0g2g"),
        'u' => (3.8, "1g1d1c2c3d 3g3c"),
        'v' => (3.2, "0g2c 3g2c"),
        'w' => (4.4, "1g1c 2g1c 2g3c 4g3c"),
        'x' => (3.4, "1g3c 3g1c"),
        'y' => (3.2, "0g2c 3g2c1b1a0a"),
        'z' => (3.4, "3g1c 1g3g 1c3c"),
        '!' => (2.0, "1i1e 1d1c1d"),
        '"' => (3.2, "1i1g 2i2g"),
        '#' => (4.2, "2j1a 3j2a 1f4f 1e3e"),
        '$' => (4.0, "2j2b 2j2b 3h3i2i1i1h1g1f3f3e3d3c2c1c1d"),
        '%' => (4.8, "4i1c 2i2h2g1g1h1i2i3h4i 3e3d3c4c4d4e3e"),
        '&' => (5.2, "5f5g4g4f3e3d3c2c1c1d1e1f2g3g3h3i2i2h2g2f3d4c5c5d"),
        '\'' => (2.0, "1h1i1h1g"),
        '(' => (2.8, "2j1i1h1f1e1d1b2b2a"),
        ')' => (2.8, "1j1i2h2f2e2d1b1a"),
        '*' => (3.2, "2i2f 1h3f 3h1f"),
        '+' => (5.2, "3h3c 1f4f"),
        ',' => (2.0, "1c1d1c1b"),
        '-' => (5.2, "1f4f"),
        '.' => (2.0, "1d1c1d"),
        '/' => (4.4, "4j0a"),
        ':' => (2.0, "1g1f1g 1d1c1d"),
        ';' => (2.0, "1g1f1g 1c1d1c1b"),
        '<' => (4.8, "4h1f4c"),
        '=' => (5.2, "1f4f 1e4e"),
        '>' => (4.8, "1h4f1c"),
        '?' => (3.6, "1h1i2i3i3h3g3f2f2e 2d2c2d"),
        '@' => (5.4, "4g3g3h2h2g2f2e2d3d3e 2h2g2f2e2d 4h3e4d5e5f5g4h4i3i2i1h1g1f1e1d2c3c4c4d 4h4e4d"),
        '[' => (2.8, "1j1a 1j1a 1j2j 1a2a"),
        '\\' => (2.8, "0i3b"),
        ']' => (2.8, "2j2a 2j2a 1j2j 1a2a"),
        '^' => (3.2, "1g2h2g 1f2h3f 2h2c"),
        '_' => (3.2, "0b3b"),
        '`' => (2.0, "1i1h1g1h"),
        '{' => (2.8, "2j1j1i1h2g2f1f 1j1i1h2h2g2f1f2e2d2c1c1b1a 1e2e2d1d1c1b1a2a"),
        '|' => (1.6, "1j1a"),
        '}' => (2.8, "1j2j2i2h1h1g1f2f 1j2i1h1g1f2f1e1d1c2b1a 2e1e1d2c2b1a"),
        '~' => (4.8, "1e1f2f3e4e4f 1e1f2f3e4e4f"),
        '°' => (1.71, "0i0h0g1g1h1i0i"),
        '•' => (1.71, "0f0e0d1d1e1f0f"),
        '±' => (3.9, "2i2e 1g3g 1c3c"),
        'Ø' => (4.4, "2i1i1h1g1e1d1c2c3c3d4d4e4g4h3h3i2i 4i1c"),
        'ø' => (3.8, "2g1g1f1e1d1c2c3c3d3e3f3g2g 3g1c"),
        '⌀' => (4.4, "2i1i1h1g1e1d1c2c3c3d4d4e4g4h3h3i2i 4i1c"),
        '∅' => (4.4, "2i1i1h1g1e1d1c2c3c3d4d4e4g4h3h3i2i 4i1c"),
        '\u{00A1}' => (2.0, "1c1g 1h1i1h"),
        '\u{00A2}' => (3.6, "3f3g2g1g1f1e1d1c2c3c3d 2h2c"),
        '\u{00A3}' => (4.0, "2i1h1g2g3g3h2i 1i1c 1c3c 0f4f"),
        '\u{00A4}' => (3.8, "2g1f1e1d2c2d3d3e3f2f2g 0e3e 2i2a"),
        '\u{00A5}' => (3.6, "0i2f2c 3i2f 1f3f 1e3e"),
        '\u{00A6}' => (1.6, "1i1f 1d1b"),
        '\u{00A7}' => (3.2, "0i0h0g1g1h1i0i 1e1d1c2c2d2e1e"),
        '\u{00A8}' => (2.32, "1i1h 2i2h"),
        '\u{00A9}' => (4.14, "2i1i1h1g1f1e1d2d3d3e3f3g3h3i2i 3g2h1g1f1e2e3e"),
        '\u{00AA}' => (3.0, "3i3g 3h2i1i1h1g2g3g"),
        '\u{00AB}' => (5.84, "3h0f3d 5h2f5d"),
        '\u{00AC}' => (5.6, "1f4f 4f4d"),
        '\u{00AE}' => (4.14, "2i1i1h1g1f1e1d2d3d3e3f3g3h3i2i 1h1e 1h2h2g3g2g2f1f 2f3e"),
        '\u{00AF}' => (5.2, "1i4i"),
        '\u{00B2}' => (3.0, "1h1i2i3i3h2g1e3e"),
        '\u{00B3}' => (3.0, "1i3i2h3g3f2f2e1f"),
        '\u{00B9}' => (2.4, "1h2h2i2e"),
        '\u{00B4}' => (2.0, "1i1h"),
        '\u{00B5}' => (4.2, "1g0a 1f1d1c2c3d3e 3g3e3d3c4d"),
        '\u{00B6}' => (3.96, "1h1c 1h3h3g3f3e1e 1j1b"),
        '\u{00B7}' => (1.6, "1e1d"),
        '\u{00B8}' => (1.4, "1c1d"),
        '\u{00BA}' => (3.0, "2i1i1h1g2g3g3h2i"),
        '\u{00BB}' => (5.84, "0h3f0d 2h5f2d"),
        '\u{00BC}' => (5.2, "1h1i1f 4i2b 4e3c5c 4e4b"),
        '\u{00BD}' => (5.2, "1h1i1f 4i2b 3e4e5e5d4d3b5b"),
        '\u{00BE}' => (5.2, "1i2i1h2h2g2f1f0f 4i2b 4e3c5c 4e4b"),
        '\u{00BF}' => (3.6, "3d3c2c1c1d1e1f2f2g 2h2i2h"),
        '\u{00C6}' => (5.21, "2i0c 2i3c 1e3e 3i3c 3i5i 3f4f 3c5c"),
        '\u{00D0}' => (4.2, "1i1c 1i2i3i3h4g4e3d3c2c1c 2i0g"),
        '\u{00D7}' => (3.0, "1g3c 3g1c"),
        '\u{00DE}' => (4.2, "1i1c 1h3h3g3f1f"),
        '\u{00DF}' => (3.15, "1i1c 1i3i3h3g3f 1f3f3e3d3c1c"),
        '\u{00E6}' => (5.15, "3g3c 3f2f2g1f1e1d2c2d3d 3e5e5f4g3f3e3d4c5d"),
        '\u{00F0}' => (5.0, "3i3c 3f3g2g1g1f1e1d1c2c3c3d 5i3g"),
        '\u{00F7}' => (5.2, "1e4e 3g2f3f3g 3d2d3c3d"),
        '\u{00FE}' => (4.2, "1g1a 1f1g2g3g3f3e3d3c2c1c1d 3j3c"),
        '\u{00C0}' => (3.6, concat!("2i0c 2i3c 1e3e", " 1k2j")),
        '\u{00C1}' => (3.6, concat!("2i0c 2i3c 1e3e", " 2k1j")),
        '\u{00C2}' => (3.6, concat!("2i0c 2i3c 1e3e", " 2l2k 1k2l2k 2l2j")),
        '\u{00C3}' => (3.6, concat!("2i0c 2i3c 1e3e", " 1j1k2k2j3j3k 1j1k2k2j3j3k")),
        '\u{00C4}' => (3.6, concat!("2i0c 2i3c 1e3e", " 1k1j 2k2j")),
        '\u{00C5}' => (3.6, concat!("2i0c 2i3c 1e3e", " 2l1l1k1j2j2k2l")),
        '\u{00C7}' => (4.2, concat!("4h3h3i2i1i1h1g1e1d1c2c3c3d4d", " 2c2d")),
        '\u{00C8}' => (3.8, concat!("1i1c 1i3i 1f2f 1c3c", " 2k3j")),
        '\u{00C9}' => (3.8, concat!("1i1c 1i3i 1f2f 1c3c", " 3k2j")),
        '\u{00CA}' => (3.8, concat!("1i1c 1i3i 1f2f 1c3c", " 2l2k 2k2l3k 2l2j")),
        '\u{00CB}' => (3.8, concat!("1i1c 1i3i 1f2f 1c3c", " 2k2j 3k3j")),
        '\u{00CC}' => (1.6, concat!("1i1c", " 0k1j")),
        '\u{00CD}' => (1.6, concat!("1i1c", " 1k0j")),
        '\u{00CE}' => (1.6, concat!("1i1c", " 1l1k 0k1l1k 1l1j")),
        '\u{00CF}' => (1.6, concat!("1i1c", " 0k0j 1k1j")),
        '\u{00D1}' => (4.4, concat!("1i1c 1i4c 4i4c", " 1j1k2k2j3j3k 1j1k2k2j3j3k")),
        '\u{00D2}' => (4.4, concat!("2i1i1h1g1e1d1c2c3c3d4d4e4g4h3h3i2i", " 2k3j")),
        '\u{00D3}' => (4.4, concat!("2i1i1h1g1e1d1c2c3c3d4d4e4g4h3h3i2i", " 3k2j")),
        '\u{00D4}' => (4.4, concat!("2i1i1h1g1e1d1c2c3c3d4d4e4g4h3h3i2i", " 2l2k 2k2l3k 2l2j")),
        '\u{00D5}' => (4.4, concat!("2i1i1h1g1e1d1c2c3c3d4d4e4g4h3h3i2i", " 1j1k2k2j3j3k 1j1k2k2j3j3k")),
        '\u{00D6}' => (4.4, concat!("2i1i1h1g1e1d1c2c3c3d4d4e4g4h3h3i2i", " 2k2j 3k3j")),
        '\u{00D9}' => (4.4, concat!("1i1e1d1c2c3c3d4e4i", " 2k3j")),
        '\u{00DA}' => (4.4, concat!("1i1e1d1c2c3c3d4e4i", " 3k2j")),
        '\u{00DB}' => (4.4, concat!("1i1e1d1c2c3c3d4e4i", " 2l2k 2k2l3k 2l2j")),
        '\u{00DC}' => (4.4, concat!("1i1e1d1c2c3c3d4e4i", " 2k2j 3k3j")),
        '\u{00DD}' => (3.6, concat!("0i2f2c 3i2f", " 2k1j")),
        '\u{00E0}' => (3.8, concat!("3g3c 3f3g2g1g1f1e1d1c2c3c3d", " 1i2h")),
        '\u{00E1}' => (3.8, concat!("3g3c 3f3g2g1g1f1e1d1c2c3c3d", " 2i1h")),
        '\u{00E2}' => (3.8, concat!("3g3c 3f3g2g1g1f1e1d1c2c3c3d", " 2j2k2j 1j2j 2j2h")),
        '\u{00E3}' => (3.8, concat!("3g3c 3f3g2g1g1f1e1d1c2c3c3d", " 1h1i2i2h3h3i 1h1i2i2h3h3i")),
        '\u{00E4}' => (3.8, concat!("3g3c 3f3g2g1g1f1e1d1c2c3c3d", " 1i1h 2i2h")),
        '\u{00E5}' => (3.8, concat!("3g3c 3f3g2g1g1f1e1d1c2c3c3d", " 2j1j1i1h2h2i2j")),
        '\u{00E7}' => (3.6, concat!("3f3g2g1g1f1e1d1c2c3c3d", " 2c2d")),
        '\u{00E8}' => (3.6, concat!("1e3e3f3g2g1g1f1e1d1c2c3c3d", " 1i2h")),
        '\u{00E9}' => (3.6, concat!("1e3e3f3g2g1g1f1e1d1c2c3c3d", " 2i1h")),
        '\u{00EA}' => (3.6, concat!("1e3e3f3g2g1g1f1e1d1c2c3c3d", " 2j2k2j 1j2j 2j2h")),
        '\u{00EB}' => (3.6, concat!("1e3e3f3g2g1g1f1e1d1c2c3c3d", " 1i1h 2i2h")),
        '\u{00EC}' => (1.6, concat!("1g1c", " 0i1h")),
        '\u{00ED}' => (1.6, concat!("1g1c", " 1i0h")),
        '\u{00EE}' => (1.6, concat!("1g1c", " 1j1k1j 0j1j 1j1h")),
        '\u{00EF}' => (1.6, concat!("1g1c", " 0i0h 1i1h")),
        '\u{00F1}' => (3.8, concat!("1g1c 1f1g2g3g3f3c", " 1h1i2i2h3h3i 1h1i2i2h3h3i")),
        '\u{00F2}' => (3.8, concat!("2g1g1f1e1d1c2c3c3d3e3f3g2g", " 1i2h")),
        '\u{00F3}' => (3.8, concat!("2g1g1f1e1d1c2c3c3d3e3f3g2g", " 2i1h")),
        '\u{00F4}' => (3.8, concat!("2g1g1f1e1d1c2c3c3d3e3f3g2g", " 2j2k2j 1j2j 2j2h")),
        '\u{00F5}' => (3.8, concat!("2g1g1f1e1d1c2c3c3d3e3f3g2g", " 1h1i2i2h3h3i 1h1i2i2h3h3i")),
        '\u{00F6}' => (3.8, concat!("2g1g1f1e1d1c2c3c3d3e3f3g2g", " 1i1h 3i3h")),
        '\u{00F9}' => (3.8, concat!("1g1d1c2c3d 3g3c", " 1i2h")),
        '\u{00FA}' => (3.8, concat!("1g1d1c2c3d 3g3c", " 2i1h")),
        '\u{00FB}' => (3.8, concat!("1g1d1c2c3d 3g3c", " 2j2k2j 1j2j 2j2h")),
        '\u{00FC}' => (3.8, concat!("1g1d1c2c3d 3g3c", " 1i1h 3i3h")),
        '\u{00FD}' => (3.2, concat!("0g2c 3g2c1b1a0a", " 2i1h")),
        '\u{00FF}' => (3.2, concat!("0g2c 3g2c1b1a0a", " 1i1h 2i2h")),
        '\u{0178}' => (3.6, concat!("0i2f2c 3i2f", " 1k1j 2k2j")),
        _ => return None,
    })
}

/// Decode one stroke string into point lists in font units.
pub(crate) fn strokes(spec: &str) -> Vec<Vec<(f64, f64)>> {
    spec.split(' ')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let b = s.as_bytes();
            b.chunks(2)
                .filter_map(|p| {
                    let x = f64::from(p.first()?.checked_sub(b'0')?);
                    let y = f64::from(p.get(1)?.checked_sub(b'a')?) - 2.0;
                    Some((x, y))
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_sign_has_two_loops_and_reaches_cap_height() {
        let (_, spec) = glyph('§').unwrap();
        let paths = strokes(spec);
        let loops = paths.iter().filter(|path| path.len() >= 4 && path.first() == path.last()).count();
        assert_eq!(loops, 2, "a section sign must not look like a lowercase s");
        let top = paths.iter().flatten().map(|&(_, y)| y).fold(f64::NEG_INFINITY, f64::max);
        assert!((top - CAP).abs() < f64::EPSILON);
    }

    #[test]
    fn capital_thorn_keeps_its_bowl_in_the_upper_half_of_the_stem() {
        let (_, spec) = glyph('Þ').unwrap();
        let paths = strokes(spec);
        let [stem, bowl] = paths.as_slice() else { panic!("expected a stem and a bowl") };
        let bottom = stem.iter().map(|&(_, y)| y).fold(f64::INFINITY, f64::min);
        let top = stem.iter().map(|&(_, y)| y).fold(f64::NEG_INFINITY, f64::max);
        let middle = f64::midpoint(bottom, top);
        assert!(bowl.iter().all(|&(_, y)| y >= middle && y < top));
    }

    #[test]
    fn pound_sign_has_a_closed_upper_loop() {
        let (_, spec) = glyph('£').unwrap();
        let paths = strokes(spec);
        assert!(paths.iter().any(|path| path.len() >= 4 && path.first() == path.last() && path.iter().all(|&(_, y)| y >= CAP / 2.0)));
    }

    #[test]
    fn inverted_question_mark_rotates_the_regular_mark_in_the_cap_box() {
        let (width, normal) = glyph('?').unwrap();
        let (_, inverted) = glyph('¿').unwrap();
        // The Hershey '?' advance (3.6) is not an integer, so the rotation is
        // compared after the same half-up rounding the table itself uses.
        let rotate = |(x, y): (f64, f64)| ((width - x).round(), CAP - y);
        let rotated: Vec<Vec<_>> = strokes(normal).into_iter().map(|path| path.into_iter().map(rotate).collect()).collect();
        assert_eq!(strokes(inverted), rotated);
    }

    #[test]
    fn division_dots_have_equal_clearance_from_the_bar() {
        let (_, spec) = glyph('÷').unwrap();
        let paths = strokes(spec);
        let [bar, upper, lower] = paths.as_slice() else { panic!("expected a bar and two dots") };
        let y = bar[0].1;
        let upper_bottom = upper.iter().map(|&(_, y)| y).fold(f64::INFINITY, f64::min);
        let lower_top = lower.iter().map(|&(_, y)| y).fold(f64::NEG_INFINITY, f64::max);
        assert!(upper_bottom > y && lower_top < y);
        assert!(((upper_bottom - y) - (y - lower_top)).abs() < f64::EPSILON);
    }

    /// The i-family accents sit on the dotless stem: no dot stroke between the
    /// stem and the accent (the plain `i` keeps its two-point dot; `ï`'s right
    /// diaeresis dot is point-identical to it, and is the accent itself).
    #[test]
    fn accented_i_letters_have_no_dot_stroke() {
        let dot = vec![(1.0, 6.0), (1.0, 5.0)];
        let dots = |spec: &str| strokes(spec).iter().filter(|p| **p == dot).count();
        let (_, dotted) = glyph('i').unwrap();
        assert_eq!(dots(dotted), 1, "plain i keeps its dot: {dotted}");
        for cp in 0x00EC..=0x00EF {
            let c = char::from_u32(cp).unwrap();
            let (_, spec) = glyph(c).unwrap();
            let want = if cp == 0x00EF { 1 } else { 0 };
            assert_eq!(dots(spec), want, "{c} dot strokes (accent only): {spec}");
        }
    }

    /// Every diaeresis letter draws two separated dots: a repeated stroke at
    /// one x position draws only one dot, so the umlaut must not collapse.
    #[test]
    fn diaeresis_letters_have_two_distinct_dot_strokes() {
        let dots_of = |spec: &str| -> Vec<f64> {
            strokes(spec)
                .into_iter()
                .filter(|path| path.len() == 2 && path[0].0 == path[1].0 && (path[0].1 - path[1].1).abs() == 1.0)
                .map(|path| path[0].0)
                .collect()
        };
        for c in "äëïöüÿÄËÏÖÜŸ".chars() {
            let (_, spec) = glyph(c).unwrap();
            let xs = dots_of(spec);
            assert_eq!(xs.len(), 2, "{c} has two dot strokes: {spec}");
            assert_ne!(xs[0], xs[1], "{c}'s dots sit at separate x positions: {spec}");
        }
    }
}
