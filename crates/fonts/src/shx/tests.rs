//! SHX tests. Every font here is compiled from shape source written for these tests: no font
//! file is read from disk or committed.

use std::f64::consts::PI;

use cadcraft_geom::Vec2;

use super::*;
use crate::{TextFont, TextParams};

/// A small dual-orientation text font: 6 units above, 2 below.
pub(crate) const TEXT_FONT: &str = "\
;; CADCraft test font (written for the tests)
*0,4,cadcraft test
6,2,2,0
*32,3,SPACE
2,060,0
; A: up 6, right 4, down 6, then a gap of 2
*65,7,UCA
1,064,040,06C,2,020,0
; B: a displacement out and back, then 5 on
*66,10,UCB
2,010,1,8,(3,4),8,(-3,-4),2,050,0
; C: vertical-only moves (code 14)
*67,12,UCC
2,14,8,(0,-8),1,064,2,14,8,(0,-6),040,0
; the degree sign: a full octant circle
*256,12,DEGREE
2,8,(1,4),1,10,(1,0),2,8,(2,-4),0
*257,6,PLUSMINUS
1,040,2,020,0
*258,6,DIAMETER
1,044,2,020,0
";

/// A Unicode font with the same letters, a subshape and the diameter sign at U+2205.
const UNI_FONT: &str = "\
*UNIFONT,6,cadcraft uni
6,2,0,0,0,0
*00041,7,uca
1,064,040,06C,2,020,0
*000C5,9,ring a
7,00041,2,8,(-4,7),1,040,2,8,(2,-7),0
*02205,6,diameter
1,044,2,020,0
";

/// A big font with Shift-JIS lead bytes: one square character (U+3042, 0x82A0).
const BIG_FONT: &str = "\
*BIGFONT 2,1,081,09F
*0,4,cadcraft big
8,0,0,0
*082A0,7,square
1,080,084,088,08C,2,080,0
";

/// An extended big font: two primitives of a 16 x 16 cell drawn into one character.
const EXT_BIG_FONT: &str = "\
*BIGFONT 2,1,081,09F
*0,5,cadcraft ext
16,0,0,16,0
*08F01,10,box
4,2,1,080,084,088,08C,3,2,0
*082A2,20,two boxes
7,0,08F01,0,0,8,16,7,0,08F01,8,0,8,16,2,4,2,080,3,2,0
";

fn font(src: &str) -> ShxFont {
    ShxFont::parse(&compile(src).unwrap()).unwrap()
}

/// A shape file (no font record) with one shape from `spec`.
fn one(spec: &str) -> ShxFont {
    font(&format!("*1,1,T\n{spec}\n"))
}

fn adv(spec: &str) -> Vec2 {
    one(spec).glyph(1, false).unwrap().advance
}

fn close(a: Vec2, b: Vec2) -> bool {
    (a - b).len() < 1e-6
}

fn dir(deg: f64) -> Vec2 {
    let r = deg.to_radians();
    Vec2::new(r.cos(), r.sin())
}

#[test]
fn every_vector_direction() {
    let want = [
        (1.0, 0.0),
        (1.0, 0.5),
        (1.0, 1.0),
        (0.5, 1.0),
        (0.0, 1.0),
        (-0.5, 1.0),
        (-1.0, 1.0),
        (-1.0, 0.5),
        (-1.0, 0.0),
        (-1.0, -0.5),
        (-1.0, -1.0),
        (-0.5, -1.0),
        (0.0, -1.0),
        (0.5, -1.0),
        (1.0, -1.0),
        (1.0, -0.5),
    ];
    for (d, (x, y)) in want.iter().enumerate() {
        let a = adv(&format!("02{d:X},0"));
        assert!(close(a, Vec2::new(2.0 * x, 2.0 * y)), "direction {d}: {a:?}");
    }
    // Length 15, the longest vector.
    assert!(close(adv("0F0,0"), Vec2::new(15.0, 0.0)));
}

#[test]
fn pen_up_down_scale_push_pop() {
    let f = one("2,010,1,020,2,010,1,010,0");
    let g = f.glyph(1, false).unwrap();
    assert_eq!(g.strokes, vec![vec![Vec2::new(1.0, 0.0), Vec2::new(3.0, 0.0)], vec![Vec2::new(4.0, 0.0), Vec2::new(5.0, 0.0)]]);
    // 4 multiplies, 3 divides: 3 + 1.
    assert!(close(adv("4,3,010,3,3,010,0"), Vec2::new(4.0, 0.0)));
    // Push, draw, pop: the next run starts where the push was.
    let g = one("5,040,6,014,0").glyph(1, false).unwrap();
    assert_eq!(g.strokes.len(), 2);
    assert!(close(g.strokes[1][0], Vec2::ZERO) && close(g.advance, Vec2::new(0.0, 1.0)));
    // An unmatched pop is ignored.
    assert!(close(adv("6,010,0"), Vec2::new(1.0, 0.0)));
}

#[test]
fn displacements() {
    assert!(close(adv("8,(-3,5),0"), Vec2::new(-3.0, 5.0)));
    assert!(close(adv("9,(1,1),(2,-1),(-127,0),(0,0),0"), Vec2::new(-124.0, 0.0)));
}

#[test]
fn octant_and_fractional_arcs() {
    // A full circle comes back to where it started.
    let g = one("10,(2,0),0").glyph(1, false).unwrap();
    assert!(close(g.advance, Vec2::ZERO));
    let maxx = g.strokes.iter().flatten().map(|p| p.x).fold(f64::MIN, f64::max);
    assert!((maxx - 0.0).abs() < 1e-9 && g.strokes.iter().flatten().any(|p| (p.x + 4.0).abs() < 1e-6), "circle left of the pen");
    // Clockwise from octant 4 (180°), three octants: ends at 45°.
    assert!(close(adv("10,(1,-043),0"), dir(45.0) - dir(180.0)));
    // Counter-clockwise quarter from 0°.
    assert!(close(adv("10,(3,002),0"), (dir(90.0) - dir(0.0)) * 3.0));
    // The documented fractional example: 55° to 95°, radius 3 (start octant 1, two octants).
    let a0 = 45.0 + 56.0 / 256.0 * 45.0;
    let a1 = 90.0 + 28.0 / 256.0 * 45.0;
    assert!(close(adv("11,(56,28,0,3,012),0"), (dir(a1) - dir(a0)) * 3.0));
    // High radius byte: 256 + 4.
    assert!(close(adv("11,(0,0,1,4,001),0"), (dir(45.0) - dir(0.0)) * 260.0));
}

#[test]
fn bulge_arcs() {
    // A counter-clockwise semicircle up the chord bulges to the right... of the chord's left
    // normal: from (0,0) to (0,4) about (0,2), through (2,2).
    let g = one("12,(0,4,127),0").glyph(1, false).unwrap();
    assert!(close(g.advance, Vec2::new(0.0, 4.0)));
    assert!(g.strokes.iter().flatten().any(|p| close(*p, Vec2::new(2.0, 2.0))), "{:?}", g.strokes);
    // Bulge 0 is a straight line.
    assert_eq!(one("12,(3,0,0),0").glyph(1, false).unwrap().strokes, vec![vec![Vec2::ZERO, Vec2::new(3.0, 0.0)]]);
    // Polyarc: two arcs, then the (0,0) end without a bulge.
    let g = one("13,(4,0,127),(0,4,-127),(0,0),010,0").glyph(1, false).unwrap();
    assert!(close(g.advance, Vec2::new(5.0, 4.0)));
    assert!(g.strokes.iter().flatten().any(|p| (p.y + 2.0).abs() < 1e-6), "first arc dips below");
}

#[test]
fn vertical_only_commands_and_text_font_record() {
    let f = font(TEXT_FONT);
    assert_eq!((f.kind(), f.name(), f.above(), f.below(), f.is_dual(), f.is_font()), (ShxKind::Shapes, "cadcraft test", 6.0, 2.0, true, true));
    let h = f.glyph(67, false).unwrap();
    assert_eq!(h.strokes, vec![vec![Vec2::ZERO, Vec2::new(0.0, 6.0)]]);
    let v = f.glyph(67, true).unwrap();
    assert_eq!(v.strokes, vec![vec![Vec2::new(0.0, -8.0), Vec2::new(0.0, -2.0)]]);
    assert!(close(v.advance, Vec2::new(4.0, -8.0)));
    // A font that isn't dual runs code 14's command in horizontal text too.
    let g = one("2,14,8,(0,-8),0").glyph(1, false).unwrap();
    assert!(close(g.advance, Vec2::new(0.0, -8.0)));
    assert_eq!(f.shape_number("ucb"), Some(66));
    assert_eq!(f.shape_name(65).as_deref(), Some("UCA"));
    assert_eq!(f.shape_numbers().first(), Some(&32));
}

#[test]
fn subshapes_shapes_unicode_and_extended_big_font() {
    let s = font("*1,4,BAR\n1,030,0\n*2,6,TWO\n7,1,7,1,0\n");
    assert!(close(s.glyph(2, false).unwrap().advance, Vec2::new(6.0, 0.0)));
    let u = font(UNI_FONT);
    assert_eq!((u.kind(), u.name(), u.above(), u.encoding()), (ShxKind::Unifont, "cadcraft uni", 6.0, 0));
    let ring = u.glyph(0xC5, false).unwrap();
    assert_eq!(ring.strokes.len(), 2, "the A and the ring's bar");
    assert!(close(ring.advance, Vec2::new(8.0, 0.0)));
    let e = font(EXT_BIG_FONT);
    assert_eq!((e.kind(), e.above()), (ShxKind::BigFont, 16.0));
    let g = e.glyph(0x82A2, false).unwrap();
    assert_eq!(g.strokes.len(), 2);
    let xs: Vec<(f64, f64)> = g.strokes.iter().map(|s| s.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)))).collect();
    assert_eq!(xs, vec![(0.0, 8.0), (8.0, 16.0)], "each primitive squeezed into half the cell");
    let ys = g.strokes.iter().flatten().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
    assert_eq!(ys, (0.0, 16.0));
    assert!(close(g.advance, Vec2::new(16.0, 0.0)));
}

#[test]
fn big_font_header_and_escape_ranges() {
    let b = font(BIG_FONT);
    assert_eq!(b.kind(), ShxKind::BigFont);
    assert_eq!(b.escape_ranges(), &[(0x81, 0x9F)]);
    assert!(b.is_lead_byte(0x82) && !b.is_lead_byte(0x41) && !b.is_lead_byte(0xA0));
    assert_eq!(b.above(), 8.0);
    assert!(b.has_shape(0x82A0));
}

#[test]
fn cyclic_and_deep_subshapes_are_bounded() {
    let f = font("*1,3,SELF\n7,1,0\n*2,3,A\n7,3,0\n*3,3,B\n7,2,0\n*4,3,MISSING\n7,9,0\n");
    for n in 1..=4 {
        assert!(f.glyph(n, false).is_none(), "shape {n}");
    }
    // A chain deeper than the bound fails; a shallow one draws.
    let mut src = String::new();
    for n in 1..=40u16 {
        if n == 40 {
            src.push_str(&format!("*{n},2,L\n010,0\n"));
        } else {
            src.push_str(&format!("*{n},3,L\n7,{},0\n", n + 1));
        }
    }
    let f = font(&src);
    assert!(f.glyph(1, false).is_none() && f.glyph(30, false).is_some());
    // Doubling with subshapes: 2^n steps are cut off by the step bound.
    let mut src = String::from("*1,2,L\n010,0\n");
    for n in 2..=10u16 {
        src.push_str(&format!("*{n},9,D\n7,{0},7,{0},7,{0},7,{0},0\n", n - 1));
    }
    let f = font(&src);
    assert!(f.glyph(10, false).is_none() && f.glyph(3, false).is_some());
    // Pushes without pops, and runaway scales.
    let pushes = format!("{}0", "5,".repeat(100));
    assert!(one(&pushes).glyph(1, false).is_none());
    let scales = format!("{}010,0", "4,255,".repeat(10));
    assert!(one(&scales).glyph(1, false).is_none());
    // A zero radius or a zero factor draws nothing and doesn't fail.
    assert!(one("10,(0,001),4,0,010,0").glyph(1, false).is_some());
}

/// Parse every prefix and many mutations of `bytes`; draw every shape of whatever parses.
fn hammer(bytes: &[u8]) {
    let draw = |b: &[u8]| {
        if let Ok(f) = ShxFont::parse(b) {
            for n in f.shape_numbers() {
                let _ = f.glyph(n, false);
                let _ = f.glyph(n, true);
            }
            let _ = f.shape_number("X");
        }
    };
    for n in 0..=bytes.len() {
        draw(&bytes[..n]);
    }
    let mut seed: u64 = 0x5EED_1234;
    for _ in 0..2000 {
        let mut b = bytes.to_vec();
        for _ in 0..3 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let i = (seed >> 33) as usize % b.len().max(1);
            if let Some(x) = b.get_mut(i) {
                *x = (seed >> 24) as u8;
            }
        }
        draw(&b);
    }
}

#[test]
fn hostile_files_never_panic() {
    for src in [TEXT_FONT, UNI_FONT, BIG_FONT, EXT_BIG_FONT] {
        hammer(&compile(src).unwrap());
    }
    // Counts far beyond the data.
    let mut shapes = parse::SHAPES_10.to_vec();
    shapes.extend([1, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(ShxFont::parse(&shapes).err(), Some(ShxError::Truncated));
    let mut big = parse::BIGFONT.to_vec();
    big.extend([0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(ShxFont::parse(&big).err(), Some(ShxError::TooLarge));
    let mut big = parse::BIGFONT.to_vec();
    big.extend([0xFF, 0xFF, 0xFF, 0xFF, 0, 0]);
    assert_eq!(ShxFont::parse(&big).err(), Some(ShxError::Truncated));
    // A big font index pointing anywhere.
    let mut big = parse::BIGFONT.to_vec();
    big.extend([1, 0, 1, 0, 0, 0, 0x41, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F]);
    assert_eq!(ShxFont::parse(&big).err(), Some(ShxError::Empty));
    let mut uni = parse::UNIFONT.to_vec();
    uni.extend([0xFF, 0xFF, 0xFF, 0xFF, 2, 0, b'x', 0]);
    assert_eq!(ShxFont::parse(&uni).err(), Some(ShxError::Empty));
    assert_eq!(ShxFont::parse(b"not a font").err(), Some(ShxError::NotShx));
    assert_eq!(ShxFont::parse(&[]).err(), Some(ShxError::NotShx));
    // Hostile shape source.
    for src in ["*1,2,X\n7\n", "*1,2,X\n9,(1,1)\n", "*99999,1,X\n0\n", "*1,1,X\n300,0\n", "010,0\n", "*1,1,X\n1,0zz,0\n", "*1,1,X\n0\n*1,1,Y\n0\n"] {
        assert!(compile(src).is_err(), "{src:?}");
    }
    assert!(compile("").is_err());
}

#[test]
fn the_glyph_cache_is_bounded_by_points() {
    // Hostile: every glyph at the point bound, so 16,384 cached glyphs would hold 2 GB.
    let mut src = format!("*2,1,HUNDRED\n{}0\n*3,3,V\n011,019,0\n", "7,3,".repeat(100));
    for n in 10..=200 {
        src.push_str(&format!("*{n},1,HEAVY\n{}0\n", "7,2,".repeat(40)));
    }
    let f = font(&src);
    for n in 10..=200 {
        assert!(f.glyph(n, false).is_some());
    }
    let c = f.cache.read().unwrap();
    let cached: usize = c.glyphs.values().flatten().map(|g| g.strokes.iter().map(Vec::len).sum::<usize>()).sum();
    assert!(cached <= MAX_CACHED_POINTS && cached == c.points, "{cached}");
}

/// Register a compiled test font under `name` (each test its own names: the table is shared).
fn reg(name: &str, src: &str) {
    register(name, &compile(src).unwrap()).unwrap();
}

#[test]
fn text_metrics_follow_the_font() {
    reg("cadcraft-test-metrics.shx", TEXT_FONT);
    let f = TextFont::resolve_style("CADCRAFT-TEST-METRICS", "", false);
    assert!(f.is_shx() && !f.is_outline());
    let h = 3.0;
    // Advances are the pen's end positions: A 6, B 6, at h / above = 0.5.
    assert!((crate::text_width(&f, "AB", h, 1.0) - 6.0).abs() < 1e-9);
    assert!((crate::text_width(&f, "AB", h, 0.5) - 3.0).abs() < 1e-9);
    let sh = crate::shape_line(&f, "AB", h, 1.0, 0.0);
    assert!((sh.width - 6.0).abs() < 1e-9);
    let ys = sh.strokes.iter().flatten().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
    assert_eq!(ys, (0.0, 3.0), "cap height = text height");
    // %%d %%p %%c come from shapes 256-258; \U+0041 is A.
    assert!((crate::text_width(&f, "%%d", h, 1.0) - 1.5).abs() < 1e-9);
    assert!((crate::text_width(&f, "%%p%%c", h, 1.0) - 4.0).abs() < 1e-9);
    assert!((crate::text_width(&f, "\\U+0041", h, 1.0) - 3.0).abs() < 1e-9);
    assert_eq!(crate::shape_line(&f, "\\U+0041", h, 1.0, 0.0), crate::shape_line(&f, "A", h, 1.0, 0.0));
    // A character the font lacks comes from the stroke font, with its advance.
    let z = crate::text_width(&f, "Z", h, 1.0);
    assert!((z - crate::stroke_advance('Z', h, 1.0)).abs() < 1e-9);
    assert!(!crate::shape_line(&f, "Z", h, 1.0, 0.0).strokes.is_empty());
    // Widths and shapes agree, with obliquing, underline and mixed fallbacks.
    for s in ["AB AZ", "%%uAB%%u", "A\u{3042}B"] {
        let sh = crate::shape_line(&f, s, h, 0.8, 0.2);
        assert!((sh.width - crate::text_width(&f, s, h, 0.8)).abs() < 1e-9, "{s}");
    }
    // Placement: centred text sits on the alignment point by the font's own width.
    let p = TextParams { h: crate::Align::Center, align_pt: Some(Vec2::new(10.0, 0.0)), ..TextParams::new(Vec2::ZERO, h) };
    let (_, bb) = crate::place(&f, "AB", &p);
    assert!((bb.center().x - 10.0).abs() < 1e-9 && (bb.width() - 6.0).abs() < 1e-9);
    // MTEXT with the style's SHX font, and its \U+ escape.
    let mp = crate::MTextParams { font: f.clone(), ..crate::MTextParams::new(Vec2::ZERO, h) };
    let m = crate::layout_mtext_with("\\U+0041B", &mp);
    assert_eq!(m.lines, vec!["AB".to_string()]);
    assert_eq!(crate::space_width(&f, h, 1.0), 3.0);
}

#[test]
fn unifont_text_and_specials() {
    reg("cadcraft-test-uni.shx", UNI_FONT);
    let f = TextFont::resolve("cadcraft-test-uni.shx");
    assert!((crate::text_width(&f, "A\u{C5}", 6.0, 1.0) - 14.0).abs() < 1e-9);
    // %%c is the diameter sign, at U+2205 in this font.
    assert!((crate::text_width(&f, "%%c", 6.0, 1.0) - 2.0).abs() < 1e-9);
}

#[test]
fn big_font_draws_double_byte_characters() {
    reg("cadcraft-test-main.shx", TEXT_FONT);
    reg("cadcraft-test-big.shx", BIG_FONT);
    let f = TextFont::resolve_style("cadcraft-test-main.shx", "cadcraft-test-big.shx", false);
    let TextFont::Shx(t) = &f else { panic!("SHX") };
    assert_eq!(t.big_font_encoding(), "Shift_JIS");
    let h = 2.5;
    // あ (Shift-JIS 82A0) fills a square cell of the text height.
    let w = crate::text_width(&f, "\u{3042}", h, 1.0);
    assert!((w - h).abs() < 1e-9, "{w}");
    let sh = crate::shape_line(&f, "A\u{3042}", h, 1.0, 0.0);
    let big: Vec<Vec2> = sh.strokes.iter().flatten().copied().filter(|p| p.x > 2.5 - 1e-9).collect();
    let ys = big.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
    assert_eq!(ys, (0.0, h));
    // Only the big font found: Latin letters from the stroke font, the big font's own.
    let f = TextFont::resolve_style("cadcraft-missing-main-font.shx", "cadcraft-test-big.shx", false);
    assert!(f.is_shx());
    assert!((crate::text_width(&f, "\u{3042}", h, 1.0) - h).abs() < 1e-9);
    assert!((crate::text_width(&f, "A", h, 1.0) - crate::stroke_advance('A', h, 1.0)).abs() < 1e-9);
    // Neither found: the stroke font as before.
    assert!(!TextFont::resolve_style("cadcraft-missing-a.shx", "cadcraft-missing-b.shx", false).is_shx());
}

#[test]
fn big_font_code_pages() {
    for (name, ranges, want) in [
        ("gbcbig.shx", vec![(0xA1, 0xFE)], "GBK"),
        ("chineset.shx", vec![(0xA1, 0xFE)], "Big5"),
        ("whgtxt.shx", vec![(0xA1, 0xFE)], "EUC-KR"),
        ("extfont2.shx", vec![(0x81, 0x9F)], "Shift_JIS"),
        ("custom.shx", vec![(0x81, 0x9F), (0xE0, 0xFC)], "Shift_JIS"),
        ("custom.shx", vec![(0xA1, 0xFE)], "GBK"),
    ] {
        let src = format!(
            "*BIGFONT 1,{},{}\n*0,4,x\n8,0,0,0\n*0FFFF,2,x\n010,0\n",
            ranges.len(),
            ranges.iter().map(|(a, b)| format!("0{a:X},0{b:X}")).collect::<Vec<_>>().join(",")
        );
        let b = std::sync::Arc::new(font(&src));
        assert_eq!(ShxText::new(None, Some(b), name, false).big_font_encoding(), want, "{name}");
    }
}

#[test]
fn vertical_text_runs_down() {
    reg("cadcraft-test-vertical.shx", TEXT_FONT);
    let v = TextFont::resolve_style("cadcraft-test-vertical.shx", "", true);
    let sh = crate::shape_line(&v, "CC", 1.0, 1.0, 0.0);
    let miny = sh.strokes.iter().flatten().map(|p| p.y).fold(f64::MAX, f64::min);
    // Two characters, each 8 units (8/6 of the height) down.
    assert!((miny + 16.0 / 6.0).abs() < 1e-9, "{miny}");
    assert!(sh.strokes.iter().flatten().all(|p| p.y <= 1e-9), "below the insertion point");
    // A font without modes 2 stays horizontal.
    reg("cadcraft-test-horizontal.shx", "*0,4,h\n6,2,0,0\n*67,3,C\n1,064,0\n");
    let h = TextFont::resolve_style("cadcraft-test-horizontal.shx", "", true);
    assert!(crate::shape_line(&h, "CC", 1.0, 1.0, 0.0).strokes.iter().flatten().all(|p| p.y >= -1e-9));
}

#[test]
fn names_and_lookup() {
    assert_eq!(table::key("ROMANS.SHX").as_deref(), Some("romans.shx"));
    assert_eq!(table::key("txt").as_deref(), Some("txt.shx"));
    assert_eq!(table::key(r"C:\Fonts\Simplex.shx").as_deref(), Some("simplex.shx"));
    assert_eq!(table::key("../x/gbcbig.shx").as_deref(), Some("gbcbig.shx"));
    for n in ["", "arial.ttf", "CADCraft Stroke", "Times New Roman", ".shx", "a\u{0}.shx"] {
        assert_eq!(table::key(n), None, "{n:?}");
    }
    assert!(register("not-a-font.ttf", &compile(TEXT_FONT).unwrap()).is_err());
    assert!(register("broken.shx", b"AutoCAD-86 shapes 1.0\r\n\x1a").is_err());
    // A path stored in a drawing only names the file.
    reg("cadcraft-test-path.shx", TEXT_FONT);
    assert!(find(r"\\server\share\CADCRAFT-TEST-PATH.SHX").is_some());
    assert!(find("cadcraft-never-registered.shx").is_none());
}

#[test]
fn arcs_follow_the_circle() {
    // Every point of an octant arc is on its circle.
    let g = one("10,(5,034),0").glyph(1, false).unwrap();
    let c = -dir(135.0) * 5.0;
    for p in g.strokes.iter().flatten() {
        assert!(((*p - c).len() - 5.0).abs() < 1e-9);
    }
    assert!(close(g.advance, (dir(135.0 + 180.0) - dir(135.0)) * 5.0));
    let _ = PI;
}

/// A one-byte font with Hebrew letters at `codes`, each shape advancing by a different amount
/// (its code's low byte in units), and a font record 6 units high.
fn hebrew_font(codes: impl Iterator<Item = u16>) -> ShxFont {
    let mut src = String::from("*0,4,hebrew\n6,2,0,0\n");
    for c in codes {
        src.push_str(&format!("*0{c:X},3,h\n8,({},0),0\n", c & 0x1F));
    }
    font(&src)
}

/// Israeli SHX fonts keep Hebrew letters at their Windows-1255 (0xE0..0xFA) or DOS 862
/// (0x80..0x9A) places: Hebrew text draws from them, while a Cyrillic font with letters at the
/// same places is not taken for Hebrew (#2316, rebuilt on #1944).
#[test]
fn hebrew_letters_draw_from_their_one_byte_places() {
    let draws = |f: ShxFont, c: char| {
        let t = ShxText::new(Some(std::sync::Arc::new(f)), None, "", false);
        super::text::width(&t, &c.to_string(), 6.0, 1.0)
    };
    // Windows-1255: alef at 0xE0 advances 0xE0 & 0x1F = 0 units; bet at 0xE1 one unit.
    assert!((draws(hebrew_font(0xE0..=0xFA), 'ב') - 1.0).abs() < 1e-9);
    // DOS 862: bet at 0x81 advances one unit.
    assert!((draws(hebrew_font(0x80..=0x9A), 'ב') - 1.0).abs() < 1e-9);
    assert_eq!(hebrew_font(0x80..=0x9A).hebrew_places(), (false, true));
    // The old degree sign at 127 isn't a letter in DOS 862: `%%d` still draws from it
    // (127 & 0x1F = 31 units).
    assert!((draws(hebrew_font((0x80..=0x9A).chain([127])), '°') - 31.0).abs() < 1e-9);
    // A Cyrillic-style font (0xC0..0xFF all drawn) is not read as Hebrew: the letter comes
    // from the built-in stroke font instead of a Cyrillic shape.
    let cyr = hebrew_font(0xC0..=0xFF);
    assert_eq!(cyr.hebrew_places(), (false, false));
    let stroke = crate::stroke_advance('ב', 6.0, 1.0);
    assert!((draws(cyr, 'ב') - stroke).abs() < 1e-9);
}

/// A font for AutoCAD's MTEXT measuring (10 units above, so 1 unit per unit at height 10):
/// `n` draws from x = 2 to 6 of an 8 advance, `c` ends in a quarter arc of radius 4 at its right
/// (drawn to x = 10, its chord-and-sagitta box to 10 + 2(√2 − 1)), `T` rises to 13 and `g`
/// reaches 3 below the baseline. A space advances 4.
const LAYOUT_FONT: &str = "\
*0,4,cadcraft layout
10,2,0,0
*32,3,SPACE
2,040,0
*110,9,LCN
2,020,1,0A4,040,0AC,2,020,0
*99,13,LCC
2,8,(2,10),1,040,10,(4,-022),06C,2,020,0
*84,9,UCT
2,010,1,0D4,2,8,(1,-13),0
*103,12,LCG
2,010,1,8,(0,-3),8,(0,3),2,010,0
";

/// MTEXT in [`LAYOUT_FONT`] at height 10, laid out by the plain path and by the paragraph path
/// (an empty `\p;` takes it), which must agree.
fn layout_both(name: &str, contents: &str, width: f64, attach: u8) -> crate::MTextLayout {
    reg(name, LAYOUT_FONT);
    let font = TextFont::resolve_style(name.trim_end_matches(".shx"), "", false);
    assert!(font.is_shx());
    let p = crate::MTextParams { width, attach, font, ..crate::MTextParams::new(Vec2::ZERO, 10.0) };
    let plain = crate::layout_mtext_with(contents, &p);
    let para = crate::layout_mtext_with(&format!("{contents}\\p;"), &p);
    assert_eq!(plain.lines, para.lines, "{contents}");
    assert_eq!(plain.strokes.len(), para.strokes.len(), "{contents}: stroke count");
    for (a, b) in plain.strokes.iter().zip(&para.strokes) {
        assert_eq!(a.len(), b.len(), "{contents}: points in a stroke");
        for (p, q) in a.iter().zip(b) {
            assert!(p.dist(*q) < 1e-9, "{contents}: {p:?} vs {q:?}");
        }
    }
    plain
}

/// The least and greatest x and y the layout draws at.
fn drawn(m: &crate::MTextLayout) -> (f64, f64, f64, f64) {
    m.strokes
        .iter()
        .flatten()
        .fold((f64::MAX, f64::MIN, f64::MAX, f64::MIN), |(x0, x1, y0, y1), p| (x0.min(p.x), x1.max(p.x), y0.min(p.y), y1.max(p.y)))
}

/// After a left tab the word's drawing starts at the stop, also on a line that keeps its
/// start because of a space formatted unlike both its neighbours (then the first side bearing
/// isn't dropped, so nothing makes up for it).
#[test]
fn mtext_puts_the_drawing_after_a_tab_at_the_stop() {
    reg("cadcraft-layout-tab.shx", LAYOUT_FONT);
    let font = TextFont::resolve_style("cadcraft-layout-tab", "", false);
    let p = crate::MTextParams { attach: 1, font, ..crate::MTextParams::new(Vec2::ZERO, 10.0) };
    for contents in ["\\pxt20;n\tnn", "\\pxt20;n\tn{\\C1; }n"] {
        let m = crate::layout_mtext_with(contents, &p);
        let after_tab = m.strokes.iter().flatten().filter(|q| q.x > 15.0 && q.x < 30.0).map(|q| q.x).fold(f64::MAX, f64::min);
        assert!((after_tab - 20.0).abs() < 1e-9, "{contents}: the word after the tab draws from {after_tab}");
    }
}

#[test]
fn mtext_wraps_a_word_by_its_drawing_not_its_advances() {
    // "n n": the second word starts at 8 + 4 = 12 and draws 4 wide, so it needs 16 (its
    // advances would need 20). AutoCAD keeps it on the line below 16 and wraps at 16 itself.
    for (w, lines) in [(16.5, 1), (16.0, 2), (15.9, 2), (19.0, 1)] {
        assert_eq!(layout_both("cadcraft-layout-wrap.shx", "n n", w, 1).lines.len(), lines, "width {w}");
    }
    // A quarter arc counts by its chord-and-sagitta box: "n c" needs 12 + 8 + 2(√2 − 1).
    let need = 20.0 + 4.0 * (2f64.sqrt() - 1.0) / 2.0;
    assert_eq!(layout_both("cadcraft-layout-arc.shx", "n c", need + 0.01, 1).lines.len(), 1);
    assert_eq!(layout_both("cadcraft-layout-arc.shx", "n c", need - 0.01, 1).lines.len(), 2);
    // An invisible right-to-left mark changes nothing: the line is measured by the same box.
    assert_eq!(layout_both("cadcraft-layout-arc.shx", "n c\u{200f}", need + 0.01, 1).lines.len(), 1);
    assert_eq!(layout_both("cadcraft-layout-arc.shx", "n c\u{200f}", need - 0.01, 1).lines.len(), 2);
    // Every space of a run counts: "n  n" needs 8 + 8 + 4.
    assert_eq!(layout_both("cadcraft-layout-spaces.shx", "n  n", 20.5, 1).lines.len(), 1);
    assert_eq!(layout_both("cadcraft-layout-spaces.shx", "n  n", 19.5, 1).lines.len(), 2);
    // Leading spaces are the line's first word: "  n" needs 8 + 4, so at 11 the spaces stay
    // alone on the first line.
    assert_eq!(layout_both("cadcraft-layout-lead.shx", "  n", 11.0, 1).lines, vec![String::new(), "n".to_string()]);
}

#[test]
fn mtext_lines_are_justified_by_their_drawing() {
    // The first character's side bearing is dropped: the drawing starts at, centres on or ends
    // at the insertion point.
    let (x0, ..) = drawn(&layout_both("cadcraft-layout-just.shx", "n n", 0.0, 1));
    assert!(x0.abs() < 1e-9, "{x0}");
    let (x0, x1, ..) = drawn(&layout_both("cadcraft-layout-just.shx", "n n", 0.0, 2));
    assert!((x0 + x1).abs() < 1e-9, "{x0} {x1}");
    let (_, x1, ..) = drawn(&layout_both("cadcraft-layout-just.shx", "n n", 0.0, 3));
    assert!(x1.abs() < 1e-9, "{x1}");
    // Leading spaces stay: " n" draws from 4 + 2 left-justified, and ends at the point right-justified.
    let (x0, ..) = drawn(&layout_both("cadcraft-layout-lead2.shx", " n", 0.0, 1));
    assert!((x0 - 6.0).abs() < 1e-9, "{x0}");
    let (_, x1, ..) = drawn(&layout_both("cadcraft-layout-lead2.shx", " n", 0.0, 3));
    assert!(x1.abs() < 1e-9, "{x1}");
    // Also on a line reordered for right-to-left text.
    let (x0, ..) = drawn(&layout_both("cadcraft-layout-lead2.shx", " n\u{200f}", 0.0, 1));
    assert!((x0 - 6.0).abs() < 1e-9, "{x0}");
    // Spaces formatted unlike both neighbouring words: the line is justified by its drawing's
    // width but drawn from its start, so the bearing stays on both sides.
    let (x0, ..) = drawn(&layout_both("cadcraft-layout-lone.shx", "{\\C1;n} {\\C3;n}", 0.0, 1));
    assert!((x0 - 2.0).abs() < 1e-9, "{x0}");
    let (_, x1, ..) = drawn(&layout_both("cadcraft-layout-lone.shx", "{\\C1;n} {\\C3;n}", 0.0, 3));
    assert!((x1 - 2.0).abs() < 1e-9, "{x1}");
    // A space in either word's format does not.
    let (x0, ..) = drawn(&layout_both("cadcraft-layout-lone.shx", "{\\C1;n} n", 0.0, 1));
    assert!(x0.abs() < 1e-9, "{x0}");
    // Nor does a space between two selections of the line's own font: each `\F` builds its own
    // font value, but they draw alike.
    let (x0, ..) = drawn(&layout_both("cadcraft-layout-lone.shx", "{\\Fcadcraft-layout-lone.shx;n} {\\Fcadcraft-layout-lone.shx;n}", 0.0, 1));
    assert!(x0.abs() < 1e-9, "{x0}");
}

#[test]
fn mtext_lines_are_placed_by_their_drawing_vertically() {
    // A first line rising above the text height drops below the top by its drawing.
    let (_, _, _, y1) = drawn(&layout_both("cadcraft-layout-top.shx", "T", 0.0, 1));
    assert!(y1.abs() < 1e-9, "{y1}");
    // A last line with a descender sits on the bottom by its drawing.
    let (_, _, y0, _) = drawn(&layout_both("cadcraft-layout-bottom.shx", "n\\Pg", 0.0, 7));
    assert!(y0.abs() < 1e-9, "{y0}");
    // So does a line with right-to-left text: its pieces move, its drawing's height stays.
    let (_, _, _, y1) = drawn(&layout_both("cadcraft-layout-rtl.shx", "T\u{5d0}", 0.0, 1));
    assert!(y1.abs() < 1e-9, "{y1}");
    let (_, _, y0, _) = drawn(&layout_both("cadcraft-layout-rtl.shx", "\u{5d0}g", 0.0, 7));
    assert!(y0.abs() < 1e-9, "{y0}");
    // The step to a line rising above the height grows by the excess: "n\PT" puts T's top at
    // -10 - (10 + 10) / 3 - 13 + 13.
    let m = layout_both("cadcraft-layout-step.shx", "n\\PT", 0.0, 1);
    let (_, _, _, y1) = drawn(&layout_both("cadcraft-layout-step.shx", "T", 0.0, 7));
    let t_top = m.strokes.iter().flatten().filter(|p| p.y < -10.0).fold(f64::MIN, |a, p| a.max(p.y));
    assert!((t_top + 10.0 + 20.0 / 3.0).abs() < 1e-9, "{t_top}");
    assert!((y1 - 13.0).abs() < 1e-9);
    // A line twice as high steps 10 more before it and 10/3 more after it.
    let m = layout_both("cadcraft-layout-h2.shx", "n\\P{\\H2x;n}\\Pn", 0.0, 1);
    let mut tops: Vec<f64> = Vec::new();
    for st in &m.strokes {
        let top = st.iter().fold(f64::MIN, |a, p| a.max(p.y));
        if !tops.iter().any(|t| (t - top).abs() < 1e-6) {
            tops.push(top);
        }
    }
    tops.sort_by(|a, b| b.total_cmp(a));
    let b2 = -10.0 - (20.0 / 3.0 + 20.0);
    let b3 = b2 - (30.0 / 3.0 + 10.0);
    assert!((tops[0] - 0.0).abs() < 1e-9 && (tops[1] - (b2 + 20.0)).abs() < 1e-9 && (tops[2] - (b3 + 10.0)).abs() < 1e-9, "{tops:?}");
}
