//! SHX tests. Text fonts are compiled from synthetic shape source written for the tests;
//! the original native insulation drafting shape is tested separately.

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
    // Placement: centred text has its ink centred on the alignment point. AutoCAD justifies SHX
    // text to the right edge of its ink, not to the last pen advance: "AB" spans 0..5 (B's ink
    // ends 4 units, 2 world units, into its advance of 3), so it starts at 7.5, not at 7.
    let p = TextParams { h: crate::Align::Center, align_pt: Some(Vec2::new(10.0, 0.0)), ..TextParams::new(Vec2::ZERO, h) };
    let (sh, _) = crate::place(&f, "AB", &p);
    let (lo, hi) = sh.strokes.iter().flatten().fold((f64::MAX, f64::MIN), |(a, b), q| (a.min(q.x), b.max(q.x)));
    assert!((f64::midpoint(lo, hi) - 10.0).abs() < 1e-9 && (hi - lo - 5.0).abs() < 1e-9, "{lo} {hi}");
    let start = crate::baseline_start(&f, "AB", &p);
    assert!((start.x - 7.5).abs() < 1e-9, "{start:?}");
    // Right-justified: the ink ends on the alignment point.
    let pr = TextParams { h: crate::Align::Right, ..p };
    assert!((crate::baseline_start(&f, "AB", &pr).x - 5.0).abs() < 1e-9);
    // MTEXT with the style's SHX font, and its \U+ escape.
    let mp = crate::MTextParams { font: f.clone(), ..crate::MTextParams::new(Vec2::ZERO, h) };
    let m = crate::layout_mtext_with("\\U+0041B", &mp);
    assert_eq!(m.lines, vec!["AB".to_string()]);
    assert_eq!(crate::space_width(&f, h, 1.0), 3.0);
}

/// A font whose glyphs keep a left bearing, as Hershey Roman Simplex does: "1" draws its ink 6..11
/// of a 20-unit advance, "7" 3..17, under a cap of 21.
const LEFT_BEARING_FONT: &str = "\
;; CADCraft test font with left bearings (written for the tests)
*0,4,cadcraft bearing test
21,7,0,0
*49,16,c49
2,8,(6,0),1,8,(0,21),8,(5,0),2,8,(9,-21),0
*55,16,c55
2,8,(3,21),1,8,(14,0),8,(-10,-21),2,8,(13,0),0
; I: one vertical stroke, 4 into an advance of 8
*73,14,UCI
2,8,(4,0),1,8,(0,21),2,8,(4,-21),0
*32,5,SPACE
2,8,(10,0),0
";

/// The left and right ends of what a line draws.
fn ink_ends(sh: &crate::Shaped) -> (f64, f64) {
    sh.strokes.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, r), q| (l.min(q.x), r.max(q.x)))
}

#[test]
fn centred_shx_text_centres_its_ink_when_glyphs_keep_a_left_bearing() {
    // From the start of the line to the middle and to the right edge of its ink, by the bearings
    // of the font above. AutoCAD justifies SHX text so (see `justify_ends`).
    reg("cadcraft-test-bearing.shx", LEFT_BEARING_FONT);
    let f = TextFont::resolve_style("CADCRAFT-TEST-BEARING", "", false);
    assert!(f.is_shx());
    let h = 21.0;
    let at = Vec2::new(100.0, 0.0);
    for (s, middle, right) in [("1", 8.5, 11.0), ("7", 10.0, 17.0), ("71", 17.0, 31.0)] {
        for a in [crate::Align::Center, crate::Align::Middle] {
            let p = TextParams { h: a, align_pt: Some(at), ..TextParams::new(Vec2::ZERO, h) };
            let start = crate::baseline_start(&f, s, &p);
            assert!((at.x - start.x - middle).abs() < 1e-9, "{s} {a:?}: {start:?}");
        }
        let p = TextParams { h: crate::Align::Right, align_pt: Some(at), ..TextParams::new(Vec2::ZERO, h) };
        assert!((at.x - crate::baseline_start(&f, s, &p).x - right).abs() < 1e-9, "{s} right");
    }
}

#[test]
fn centred_shx_text_of_one_stroke_or_leaning_back_has_its_ink_on_the_point() {
    reg("cadcraft-test-stroke.shx", LEFT_BEARING_FONT);
    let f = TextFont::resolve_style("CADCRAFT-TEST-STROKE", "", false);
    for a in [crate::Align::Center, crate::Align::Middle] {
        // "I" is as wide as its one stroke; the others lean back over their start.
        for (s, oblique) in [("I", 0.0_f64), ("I", -45.0), ("7", -45.0), ("71", 30.0)] {
            let p = TextParams { h: a, align_pt: Some(Vec2::new(100.0, 0.0)), oblique: oblique.to_radians(), ..TextParams::new(Vec2::ZERO, 21.0) };
            let (l, r) = ink_ends(&crate::place(&f, s, &p).0);
            assert!((f64::midpoint(l, r) - 100.0).abs() < 1e-9, "{s} {oblique} {a:?}: ink {l}..{r}");
        }
    }
}

#[test]
fn spaces_around_justified_shx_text_do_not_move_its_ink() {
    reg("cadcraft-test-spaces.shx", LEFT_BEARING_FONT);
    let f = TextFont::resolve_style("CADCRAFT-TEST-SPACES", "", false);
    let at = |h, s: &str| {
        let p = TextParams { h, align_pt: Some(Vec2::new(100.0, 0.0)), ..TextParams::new(Vec2::ZERO, 21.0) };
        ink_ends(&crate::place(&f, s, &p).0)
    };
    for h in [crate::Align::Center, crate::Align::Middle, crate::Align::Right] {
        let (l, r) = at(h, "71");
        for s in ["71  ", "  71"] {
            let (sl, sr) = at(h, s);
            assert!((sl - l).abs() < 1e-9 && (sr - r).abs() < 1e-9, "{h:?} {s:?}: {sl}..{sr}, not {l}..{r}");
        }
    }
    // Nothing drawn, nothing to go by: the advance.
    let p = TextParams { h: crate::Align::Right, align_pt: Some(Vec2::new(100.0, 0.0)), ..TextParams::new(Vec2::ZERO, 21.0) };
    assert!((crate::baseline_start(&f, "  ", &p).x - 80.0).abs() < 1e-9);
}

#[test]
fn fitted_shx_text_ends_its_ink_on_the_second_point() {
    reg("cadcraft-test-fit.shx", LEFT_BEARING_FONT);
    let f = TextFont::resolve_style("CADCRAFT-TEST-FIT", "", false);
    for h in [crate::Align::Fit, crate::Align::Aligned] {
        let p = TextParams { h, align_pt: Some(Vec2::new(100.0, 0.0)), ..TextParams::new(Vec2::ZERO, 21.0) };
        for s in ["71", "I"] {
            let upright = crate::fit_params(&f, s, &p);
            // The line starts at the first point, its left bearing after it, as left-justified text does.
            let (l, r) = ink_ends(&crate::place(&f, s, &p).0);
            assert!((r - 100.0).abs() < 1e-9 && l > 1.0, "{h:?} {s}: ink {l}..{r}");
            // Obliqued text takes the size upright text has, and leans past the point.
            let leaning = crate::fit_params(&f, s, &TextParams { oblique: 0.3, ..p });
            assert!((leaning.height - upright.height).abs() < 1e-9 && (leaning.width_factor - upright.width_factor).abs() < 1e-9, "{h:?} {s}");
        }
    }
}

#[test]
fn unifont_text_and_specials() {
    reg("cadcraft-test-uni.shx", UNI_FONT);
    let f = TextFont::resolve("cadcraft-test-uni.shx");
    assert!((crate::text_width(&f, "A\u{C5}", 6.0, 1.0) - 14.0).abs() < 1e-9);
    // %%c is the diameter sign, at U+2205 in this font.
    assert!((crate::text_width(&f, "%%c", 6.0, 1.0) - 2.0).abs() < 1e-9);
}

/// A `\f` font that isn't installed leaves the text in its style's font, a found one switches it.
#[test]
fn a_missing_inline_mtext_font_keeps_the_styles_font() {
    reg("cadcraft-test-inline.shx", UNI_FONT);
    let style = TextFont::resolve("cadcraft-test-inline.shx");
    let width = |contents: &str| {
        let p = crate::MTextParams { font: style.clone(), ..crate::MTextParams::new(Vec2::ZERO, 6.0) };
        crate::layout_mtext_with(contents, &p).bounds.width()
    };
    let (plain, stroke) = (width("AAAA"), width(&format!("\\f{};AAAA", crate::BUILTIN_FONT)));
    assert!((plain - stroke).abs() > 0.1, "the two fonts differ in width");
    assert!((width("{\\fNoSuchFontAnywhere|b0|i0|c161|p34;AAAA}") - plain).abs() < 1e-9);
    // Not the font in effect before the switch, which is another inline one here.
    assert!((width(&format!("\\f{};\\fNoSuchFontAnywhere;AAAA", crate::BUILTIN_FONT)) - plain).abs() < 1e-9);
}

/// `\F` can name an SHX font and its big font, which both draw the text that follows.
#[test]
fn an_inline_mtext_font_pair_switches_both_fonts() {
    reg("cadcraft-test-pair.shx", UNI_FONT);
    reg("cadcraft-test-pair-big.shx", BIG_FONT);
    let strokes = |font: TextFont, contents: &str| {
        let p = crate::MTextParams { font, ..crate::MTextParams::new(Vec2::ZERO, 6.0) };
        crate::layout_mtext_with(contents, &p).strokes
    };
    let text = "AA\u{3042}";
    let pair = TextFont::resolve_style("cadcraft-test-pair.shx", "cadcraft-test-pair-big.shx", false);
    let inline = strokes(TextFont::Stroke, &format!("\\Fcadcraft-test-pair,cadcraft-test-pair-big;{text}"));
    assert_ne!(inline, strokes(TextFont::Stroke, text));
    // The strokes, not the width: a fallback font can draw \u{3042} as wide as the big font does.
    assert_eq!(inline, strokes(pair, text));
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

/// A one-byte font, 6 units high, whose shapes advance by the given number of units, so a
/// line's width names the shapes that drew it.
fn advancing_font(shapes: &[(u16, u8)]) -> ShxText {
    let mut src = String::from("*0,4,advancing\n6,2,0,0\n");
    for (number, advance) in shapes {
        src.push_str(&format!("*0{number:X},3,s\n8,({advance},0),0\n"));
    }
    ShxText::new(Some(std::sync::Arc::new(font(&src))), None, "", false)
}

/// The width of `s` in `t` at one drawing unit per font unit, measured and shaped alike.
fn units(t: &ShxText, s: &str) -> f64 {
    let w = super::text::width(t, s, 6.0, 1.0);
    let shaped = super::text::shape(t, s, 6.0, 1.0, 0.0).width;
    assert!((w - shaped).abs() < 1e-9, "{s:?}: width {w}, shaped {shaped}");
    w
}

/// Byte 0x80, which Windows-1252 reads as the euro sign, is a character of the font when the
/// font keeps plus/minus at shape 257; in an older font, 128 is its plus/minus sign (#3205).
#[test]
fn byte_128_draws_its_shape_beside_the_special_shapes() {
    let t = advancing_font(&[(128, 11), (257, 13)]);
    assert_eq!((units(&t, "\u{20AC}"), units(&t, "%%p")), (11.0, 13.0));
    // An older font: its signs are at 127-129, and the euro sign is not one of them.
    let old = advancing_font(&[(127, 9), (128, 11), (129, 12)]);
    assert_eq!((units(&old, "%%d"), units(&old, "%%p"), units(&old, "%%c")), (9.0, 11.0, 12.0));
    assert!((units(&old, "\u{20AC}") - crate::stroke_advance('\u{20AC}', 6.0, 1.0)).abs() < 1e-9);
    // Numbers 128 and 129 typed as codes still name the shapes there.
    assert_eq!((units(&old, "%%128"), units(&old, "%%129"), units(&old, "\u{81}")), (11.0, 12.0, 12.0));
    // In a DOS 862 Hebrew font 128 is a letter (alef), with or without shape 257.
    for extra in [None, Some(257)] {
        let f = hebrew_font((0x80..=0x9A).chain(extra));
        let hebrew = ShxText::new(Some(std::sync::Arc::new(f)), None, "", false);
        assert!((units(&hebrew, "\u{20AC}") - crate::stroke_advance('\u{20AC}', 6.0, 1.0)).abs() < 1e-9);
    }
}

/// U+0080..U+009F are codes rather than printable characters: a byte Windows-1252 leaves
/// unassigned, or `%%nnn`. A one-byte font draws the shape of that number (#3205).
#[test]
fn codes_128_to_159_draw_the_shape_of_that_number() {
    let t = advancing_font(&[(128, 11), (129, 12), (130, 13), (159, 14)]);
    assert_eq!((units(&t, "%%128"), units(&t, "%%129"), units(&t, "%%130"), units(&t, "%%159")), (11.0, 12.0, 13.0, 14.0));
    // Windows-1252 reads byte 0x81 as U+0081.
    assert_eq!(units(&t, "\u{81}"), 12.0);
    // A DOS 862 Hebrew font: code 130 is gimel's place (its shape advances 0x82 & 0x1F = 2).
    let hebrew = ShxText::new(Some(std::sync::Arc::new(hebrew_font(0x80..=0x9A))), None, "", false);
    assert_eq!((units(&hebrew, "%%130"), units(&hebrew, "\u{05D2}")), (2.0, 2.0));
}

#[test]
fn soft_insulation_source_matches_embedded_non_intersecting_shape() {
    let bytes = compile(include_str!("cadcraft-soft-insulation-loop.shp")).unwrap();
    assert_eq!(bytes.as_slice(), include_bytes!("cadcraft-soft-insulation-loop.shx"));
    let f = find("cadcraft-soft-insulation-loop.shx").unwrap();
    assert!(!f.is_font());
    let glyph = f.glyph(1, false).unwrap();
    assert_eq!(glyph.strokes.len(), 1);
    let line = &glyph.strokes[0];
    assert!(line.len() > 2);
    assert!(close(line[0], Vec2::ZERO));
    assert!(close(*line.last().unwrap(), glyph.advance));
    assert!(glyph.advance.x > 0.0 && glyph.advance.y.abs() < 1e-6);
    let bounds = cadcraft_geom::Bounds2::from_points(line.iter().copied());
    let pad = glyph.advance.x * cadcraft_doc::library::SOFT_INSULATION_END_PAD_RATIO;
    assert!((bounds.min.x + pad).abs() < 1e-6 && (bounds.max.x - glyph.advance.x - pad).abs() < 1e-6);
    assert!(bounds.min.y < 0.0 && bounds.max.y > 0.0);
    assert!((bounds.min.y + bounds.max.y).abs() < 1e-6);
    assert!(line.windows(2).any(|w| w[1].x < w[0].x && w[1].y < w[0].y));
    // Repetitions overlap in x but never cross; the end and start flank have the same direction.
    let first = (line[1] - line[0]).normalized();
    let last = (line[line.len() - 1] - line[line.len() - 2]).normalized();
    assert!(close(first, last));
    let mut joined = line.clone();
    for repeat in 1..4 {
        joined.extend(line.iter().skip(1).map(|p| *p + glyph.advance * f64::from(repeat)));
    }
    let edges: Vec<_> = joined.windows(2).map(|w| cadcraft_geom::Line { a: w[0], b: w[1] }).collect();
    for (i, edge) in edges.iter().enumerate() {
        for other in edges.iter().skip(i + 2) {
            assert!(cadcraft_geom::line_line(edge, other).is_none(), "self-intersecting insulation shape");
        }
    }
}

/// A combining mark the SHX font lacks, from a fallback font that gives it a width of its own with
/// its ink right of its origin (a font that leaves marks to a shaper), is centred on the letter
/// before it and adds no width, measured or drawn (#5377).
#[test]
fn a_fallback_mark_sits_on_its_shx_letter() {
    let t = advancing_font(&[(0x6C, 4)]);
    let mark = crate::ttf::synthetic_face(&[('\u{301}', 1000)]);
    let marked = crate::ttf::with_fallback_face("cadcraft-spacing-mark", &mark, || {
        let w = super::text::width(&t, "l\u{301}", 6.0, 1.0);
        let shaped = super::text::shape(&t, "l\u{301}", 6.0, 1.0, 0.0);
        assert!((w - shaped.width).abs() < 1e-9, "width {w}, shaped {}", shaped.width);
        shaped
    });
    let letter = units(&t, "l");
    let accent = cadcraft_geom::Bounds2::from_points(marked.glyphs.iter().flatten().flatten().copied());
    assert!(!accent.is_empty(), "the mark is drawn from the fallback font");
    let mid = (accent.min.x + accent.max.x) / 2.0;
    assert!(mid > 0.0 && mid < letter, "the mark ({accent:?}) is over the letter (0 to {letter})");
    assert!((marked.width - letter).abs() < 1e-9, "the mark adds no width");
}

/// A line made right to left by an escaped control is measured as it is drawn, combining mark
/// from a fallback font included (#5377).
#[test]
fn an_escaped_right_to_left_line_is_measured_as_drawn() {
    let t = advancing_font(&[(0x6C, 4)]);
    let mark = crate::ttf::synthetic_face(&[('\u{301}', 1000)]);
    let s = "\\U+202El\\U+0301\\U+202C";
    let (w, shaped) = crate::ttf::with_fallback_face("cadcraft-spacing-mark", &mark, || {
        (super::text::width(&t, s, 6.0, 1.0), super::text::shape(&t, s, 6.0, 1.0, 0.0).width)
    });
    assert!((w - shaped).abs() < 1e-9, "width {w}, shaped {shaped}");
}

/// Combining marks with no letter before them have nothing to be drawn on: they are measured
/// with the widths they are drawn with.
#[test]
fn shx_marks_without_a_letter_are_measured_as_drawn() {
    let t = advancing_font(&[(0x6C, 4)]);
    let mark = crate::ttf::synthetic_face(&[('\u{301}', 1000)]);
    crate::ttf::with_fallback_face("cadcraft-spacing-mark", &mark, || units(&t, "\u{301}\u{301}"));
}

/// COMBINING HORN, which attaches to the right of its letter, keeps that side when an SHX font
/// lacks it and a fallback font draws it, whether or not that font gives it a width: it is drawn
/// in the right of the letter, within its span, so it doesn't run into the letter after it. It
/// adds no width (#5377).
#[test]
fn a_fallback_horn_keeps_the_right_of_its_shx_letter() {
    // U+031B has Canonical_Combining_Class 216, Attached_Above_Right (UCD DerivedCombiningClass.txt).
    // The letters are wider than the mark's ink, so the side it is drawn at shows.
    let t = advancing_font(&[(0x6F, 12), (0x6E, 12)]);
    let (letter, plain) = (units(&t, "o"), units(&t, "on"));
    for advance in [1000, 0] {
        // With no width, its font hangs its ink from the pen after its letter, left of its origin.
        let mark = crate::ttf::synthetic_face_at(&[('\u{31B}', advance)], if advance > 0 { 0 } else { -250 });
        let marked = crate::ttf::with_fallback_face("cadcraft-side-mark", &mark, || {
            let w = super::text::width(&t, "o\u{31B}n", 6.0, 1.0);
            let shaped = super::text::shape(&t, "o\u{31B}n", 6.0, 1.0, 0.0);
            assert!((w - shaped.width).abs() < 1e-9, "width {w}, shaped {}", shaped.width);
            shaped
        });
        let horn = cadcraft_geom::Bounds2::from_points(marked.glyphs.iter().flatten().flatten().copied());
        assert!(!horn.is_empty(), "advance {advance}: the mark is drawn from the fallback font");
        // The n starts where the o ends.
        assert!(horn.min.x > -1e-9 && horn.max.x < letter + 1e-9, "advance {advance}: the horn ({horn:?}) leaves the o (0 to {letter})");
        assert!(horn.min.x > letter - horn.max.x, "advance {advance}: the horn ({horn:?}) isn't at the right of the letter (0 to {letter})");
        assert!((marked.width - plain).abs() < 1e-9, "advance {advance}: the mark adds no width");
    }
}
