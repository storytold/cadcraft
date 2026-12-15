//! "CADCraft Stroke": a single-stroke drafting font, written for CADCraft on a
//! small grid (public domain / CC0 as part of this codebase). Provenance record
//! (#4048, #4054 review): the glyph shapes and advances were re-derived on this
//! grid from measurements of plotted output of AutoCAD's substitute SHX font
//! (apex and crossbar heights, tail ends, loop forms, advances). The measurements
//! and the writing of these strokes were done by the same agent workflow — there
//! was no separate measurer. The shapes were also checked against the original
//! fonts during the original investigation (12 fonts, #4048): what was compared
//! was glyph shape and advance, and what changed as a result is this
//! re-derivation. No Autodesk font files, glyph data or code are included; every
//! stroke below is original work for this codebase. Whether the method meets
//! the clean-room standard (AGENTS.md rules 23-24) is pending a maintainer
//! decision in #4054.
//!
//! Each glyph is `(width, strokes)`. A stroke is a run of points; each point is two characters:
//! an x digit `0..=6` and a y letter where `a` = -2, `c` = 0 (baseline), `g` = 4 (x-height),
//! `i` = 6 (cap height). Strokes are separated by spaces.

pub(crate) const CAP: f64 = 6.0;
pub(crate) const GAP: f64 = 1.6;

// List bullet: a small crossed diamond at mid x-height.
#[expect(clippy::too_many_lines, reason = "The stroke font is one static glyph table; splitting it would obscure the character-to-outline mapping.")]
pub(crate) fn glyph(c: char) -> Option<(f64, &'static str)> {
    Some(match c {
        ' ' => (2.4, ""),
        'A' => (4.0, "0c0e2i4e4c 0e4e"),
        'B' => (4.0, "0c0i3i4h4g3f0f 3f4e4d3c0c"),
        'C' => (4.0, "4h3i1i0h0d1c3c4d"),
        'D' => (4.0, "0c0i3i4h4d3c0c"),
        'E' => (4.0, "4i0i0c4c 0f3f"),
        'F' => (4.0, "4i0i0c 0f3f"),
        'G' => (4.0, "4h3i1i0h0d1c3c4d4f2f"),
        'H' => (4.0, "0c0i 4c4i 0f4f"),
        'I' => (2.2, "0i2i 1i1c 0c2c"),
        'J' => (4.0, "4i4d3c1c0d0e"),
        'K' => (4.0, "0c0i 4i0e 1f4c"),
        'L' => (4.0, "0i0c4c"),
        'M' => (4.0, "0c0i2f4i4c"),
        'N' => (4.0, "0c0i4c4i"),
        'P' => (4.0, "0c0i3i4h4g3f0f"),
        'Q' => (4.0, "1c0d0h1i3i4h4d3c1c 2e5c"),
        'R' => (4.0, "0c0i3i4h4g3f0f 2f4c"),
        'S' => (4.0, "4h3i1i0h0g1f3f4e4d3c1c0d"),
        'T' => (4.0, "0i4i 2i2c"),
        'U' => (4.0, "0i0d1c3c4d4i"),
        'V' => (5.85, "0i3c6i"),
        'W' => (5.85, "0i2c3f5c6i"),
        'X' => (4.0, "0i4c 0c4i"),
        'Y' => (4.0, "0i2f4i 2f2c"),
        'Z' => (4.0, "0i4i0c4c"),
        'O' | '0' => (4.0, "1c0d0h1i3i4h4d3c1c"),
        '1' => (2.1, "1h2i2c 1c3c"),
        '2' => (4.0, "0h1i3i4h4g3f1f0e0c4c"),
        '3' => (4.0, "0h1i3i4h4g3f2f 3f4e4d3c1c0d"),
        '4' => (4.0, "3c3i0c4c"),
        '5' => (4.0, "4i0i0f3f4e4d3c1c0d"),
        '6' => (4.0, "0d0g2i3i 0f3f 0d1c3c4d4e3f"),
        '7' => (4.0, "0i4i1c"),
        '8' => (4.0, "1f0g0h1i3i4h4g3f1f0e0d1c3c4d4e3f"),
        '9' => (4.0, "4f1f0g0h1i3i4h4d3c1c0d"),
        'a' => (4.0, "1c0d0f1g3g4f4d3c1c 4d5c"),
        'b' => (4.0, "0i0c 0d1c3c4d4f3g1g0f"),
        'c' => (4.0, "4f3g1g0f0d1c3c4d"),
        'd' => (4.0, "4i4c 4d3c1c0d0f1g3g4f"),
        'e' => (4.0, "0d0f1g3g4f3e0e 0d1c3c"),
        'f' => (3.9, "1c1h2i3i4h 0g4g"),
        'g' => (4.0, "4g4b3a1a0b 4f3g1g0f0d1c3c4d"),
        'h' => (4.0, "0i0c 0f1g3g4f4c"),
        'i' => (1.0, "0c0g 0h0i"),
        'j' => (3.0, "3g3b2a0a 3h3i"),
        'k' => (4.0, "0i0c 3g0d 1e3c"),
        'l' => (1.2, "1i1d2c"),
        'm' => (4.0, "0c0g 0f1g2f2c 2f3g4f4c"),
        'n' => (4.0, "0c0g 0f1g3g4f4c"),
        'o' => (4.0, "1c0d0f1g3g4f4d3c1c"),
        'p' => (4.0, "0g0a 0f1g3g4f4d3c1c0d"),
        'q' => (4.0, "4g4a 4f3g1g0f0d1c3c4d"),
        'r' => (3.9, "0c0g 0e2g3g"),
        's' => (4.0, "4f3g1g0f1e3e4d3c1c0d"),
        't' => (3.9, "1i1d2c3d 0g3g"),
        'u' => (4.0, "0g0d1c3c4d 4g4c"),
        'v' => (4.0, "0g2c4g"),
        'w' => (4.0, "0g1c2f3c4g"),
        'x' => (4.0, "0g4c 0c4g"),
        'y' => (4.0, "0g2c 4g1a0a"),
        'z' => (4.0, "0g4g0c4c"),
        '!' => (1.0, "0i0e 0d0c"),
        '"' => (2.0, "0i0g 2i2g"),
        '#' => (4.0, "1c1i 3c3i 0e4e 0g4g"),
        '$' => (4.0, "4h3i1i0h0g1f3f4e4d3c1c0d 2i2c"),
        '%' => (4.0, "0c4i 0i0h1h1i0i 3c3d4d4c3c"),
        '&' => (4.0, "1g1h2i3h3g2f1g 1g5b 2f0e0d1c3c4d 4d5e"),
        '\'' => (1.0, "0i0g"),
        '(' => (2.0, "2i1h0f0e1d2c"),
        ')' => (2.0, "0i1h2f2e1d0c"),
        '*' => (4.0, "2h2d 0g4e 0e4g"),
        '+' => (4.0, "2d2h 0f4f"),
        ',' => (1.0, "1d1c0b"),
        '-' => (4.0, "0f4f"),
        '.' => (1.0, "0c0d"),
        '/' => (4.0, "0c4i"),
        ':' => (1.0, "0c0d 0g0h"),
        ';' => (1.0, "1d1c0b 1g1h"),
        '<' => (4.0, "4h0f4d"),
        '=' => (4.0, "0e4e 0g4g"),
        '>' => (4.0, "0h4f0d"),
        '?' => (4.0, "0h1i3i4h4g2f2e 2d2c"),
        '@' => (4.0, "1c0d0h1i3i4h4d3c 1c5c 1e1f2g3g3d 1e3e 3f2e"),
        '[' => (2.0, "2i0i0c2c"),
        '\\' => (4.0, "0i4c"),
        ']' => (2.0, "0i2i2c0c"),
        '^' => (4.0, "0g2i4g"),
        '_' => (4.0, "0b4b"),
        '`' => (1.0, "0i1h"),
        '{' => (2.0, "2i1h1g0f1e1d2c"),
        '|' => (1.0, "0i0a"),
        '}' => (2.0, "0i1h1g2f1e1d0c"),
        '~' => (4.0, "0g1h3f4g"),
        '°' => (2.0, "1i0h1g2h1i"),
        '±' => (4.0, "2e2i 0g4g 0d4d"),
        'Ø' | 'ø' | '⌀' | '∅' => (4.0, "1c0d0h1i3i4h4d3c1c 0c4i"),
        '•' => (2.0, "1d0e1f2e1d 0e2e 1d1f"),
        // Original Latin diacritics, composed from our own letter bodies and marks.
        '\u{00C0}' => (4.0, concat!("0c0e2i4e4c 0e4e", " 1k3j")),
        '\u{00C1}' => (4.0, concat!("0c0e2i4e4c 0e4e", " 1j3k")),
        '\u{00C2}' => (4.0, concat!("0c0e2i4e4c 0e4e", " 0j2k4j")),
        '\u{00C3}' => (4.0, concat!("0c0e2i4e4c 0e4e", " 0j1k3j4k")),
        '\u{00C4}' => (4.0, concat!("0c0e2i4e4c 0e4e", " 1j1k 3j3k")),
        '\u{00C5}' => (4.0, concat!("0c0e2i4e4c 0e4e", " 2j1k2l3k2j")),
        '\u{00C7}' => (4.0, concat!("4h3i1i0h0d1c3c4d", " 2c3b2a1a")),
        '\u{00C8}' => (4.0, concat!("4i0i0c4c 0f3f", " 1k3j")),
        '\u{00C9}' => (4.0, concat!("4i0i0c4c 0f3f", " 1j3k")),
        '\u{00CA}' => (4.0, concat!("4i0i0c4c 0f3f", " 0j2k4j")),
        '\u{00CB}' => (4.0, concat!("4i0i0c4c 0f3f", " 1j1k 3j3k")),
        '\u{00CC}' => (2.2, concat!("0i2i 1i1c 0c2c", " 0k2j")),
        '\u{00CD}' => (2.2, concat!("0i2i 1i1c 0c2c", " 0j2k")),
        '\u{00CE}' => (2.2, concat!("0i2i 1i1c 0c2c", " 0j1k2j")),
        '\u{00CF}' => (2.2, concat!("0i2i 1i1c 0c2c", " 0j0k 2j2k")),
        '\u{00D1}' => (4.0, concat!("0c0i4c4i", " 0j1k3j4k")),
        '\u{00D2}' => (4.0, concat!("1c0d0h1i3i4h4d3c1c", " 1k3j")),
        '\u{00D3}' => (4.0, concat!("1c0d0h1i3i4h4d3c1c", " 1j3k")),
        '\u{00D4}' => (4.0, concat!("1c0d0h1i3i4h4d3c1c", " 0j2k4j")),
        '\u{00D5}' => (4.0, concat!("1c0d0h1i3i4h4d3c1c", " 0j1k3j4k")),
        '\u{00D6}' => (4.0, concat!("1c0d0h1i3i4h4d3c1c", " 1j1k 3j3k")),
        '\u{00D9}' => (4.0, concat!("0i0d1c3c4d4i", " 1k3j")),
        '\u{00DA}' => (4.0, concat!("0i0d1c3c4d4i", " 1j3k")),
        '\u{00DB}' => (4.0, concat!("0i0d1c3c4d4i", " 0j2k4j")),
        '\u{00DC}' => (4.0, concat!("0i0d1c3c4d4i", " 1j1k 3j3k")),
        '\u{00DD}' => (4.0, concat!("0i2f4i 2f2c", " 1j3k")),
        '\u{00E0}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c 4d5c", " 1i3h")),
        '\u{00E1}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c 4d5c", " 1h3i")),
        '\u{00E2}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c 4d5c", " 0h2i4h")),
        '\u{00E3}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c 4d5c", " 0h1i3h4i")),
        '\u{00E4}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c 4d5c", " 1h1i 3h3i")),
        '\u{00E5}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c 4d5c", " 2h1i2j3i2h")),
        '\u{00E7}' => (4.0, concat!("4f3g1g0f0d1c3c4d", " 2c3b2a1a")),
        '\u{00E8}' => (4.0, concat!("0d0f1g3g4f3e0e 0d1c3c", " 1i3h")),
        '\u{00E9}' => (4.0, concat!("0d0f1g3g4f3e0e 0d1c3c", " 1h3i")),
        '\u{00EA}' => (4.0, concat!("0d0f1g3g4f3e0e 0d1c3c", " 0h2i4h")),
        '\u{00EB}' => (4.0, concat!("0d0f1g3g4f3e0e 0d1c3c", " 1h1i 3h3i")),
        '\u{00EC}' => (1.0, concat!("0c0g", " 0i1h")),
        '\u{00ED}' => (1.0, concat!("0c0g", " 0h1i")),
        '\u{00EE}' => (1.0, concat!("0c0g", " 0h0i1h")),
        '\u{00EF}' => (1.0, concat!("0c0g", " 0h0i 1h1i")),
        '\u{00F1}' => (4.0, concat!("0c0g 0f1g3g4f4c", " 0h1i3h4i")),
        '\u{00F2}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c", " 1i3h")),
        '\u{00F3}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c", " 1h3i")),
        '\u{00F4}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c", " 0h2i4h")),
        '\u{00F5}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c", " 0h1i3h4i")),
        '\u{00F6}' => (4.0, concat!("1c0d0f1g3g4f4d3c1c", " 1h1i 3h3i")),
        '\u{00F9}' => (4.0, concat!("0g0d1c3c4d 4g4c", " 1i3h")),
        '\u{00FA}' => (4.0, concat!("0g0d1c3c4d 4g4c", " 1h3i")),
        '\u{00FB}' => (4.0, concat!("0g0d1c3c4d 4g4c", " 0h2i4h")),
        '\u{00FC}' => (4.0, concat!("0g0d1c3c4d 4g4c", " 1h1i 3h3i")),
        '\u{00FD}' => (4.0, concat!("0g2c 4g1a0a", " 1h3i")),
        '\u{00FF}' => (4.0, concat!("0g2c 4g1a0a", " 1h1i 3h3i")),
        '\u{0178}' => (4.0, concat!("0i2f4i 2f2c", " 1j1k 3j3k")),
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
