//! CADCraft text layout.
//!
//! Turns TEXT and MTEXT into stroke polylines with the built-in single-stroke font
//! ("CADCraft Stroke"), the user's SHX shape fonts and big fonts ([`shx`]) or glyph outlines
//! of installed TrueType fonts ([`ttf`]), with a
//! per-character fallback to installed fonts for characters the chosen font lacks. Handles the
//! `%%` control codes, alignment modes, width factor, obliquing, MTEXT inline formatting
//! (paragraphs, stacking, height changes), word wrap and attachment points.
//!
//! Right-to-left lines (Persian, Arabic, Urdu, Hebrew) go through [`bidi`] (the Unicode
//! Bidirectional Algorithm, Arabic joining) and `complex` (OpenType shaping with `harfrust`):
//! each run is shaped in the font that draws it before glyphs are placed, so the fallback font
//! drawing Arabic in a stroke-font style joins its letters too. Thai lines are shaped the same
//! way, which stacks their vowels and tone marks above and below each consonant.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod bidi;
mod complex;
mod linebreak;
mod mtext;
pub mod shx;
mod stroke;
pub mod subset;
pub mod ttf;
pub mod windows;

use cadcraft_geom::{Bounds2, Vec2};

pub use mtext::para::{
    DEFAULT_TAB, ListStyle, MTextColumnSpec, ParaAlign, ParaLineSpacing, ParaProps, Paragraphs, TabKind, list_contents, swap_paragraph_sides,
    unjustified,
};
pub use mtext::{MTextColor, MTextLayout, MTextParams, MTextPiece, layout_mtext, layout_mtext_rows, layout_mtext_with, plain_mtext, swap_red_blue};

mod craft_fonts;
pub use craft_fonts::{CRAFT_FONTS, CraftFont};
#[cfg(target_arch = "wasm32")]
pub use craft_fonts::{SERVED_FONTS, ServedFace};

/// Name of the built-in font.
pub const BUILTIN_FONT: &str = "CADCraft Stroke";

/// Whether a style font name denotes an SHX font. An extensionless installed outline font keeps
/// its outline behavior; an unrecognized bare name is treated as an SHX name without `.shx`.
pub fn is_shx_name(name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() || name.eq_ignore_ascii_case(BUILTIN_FONT) {
        return false;
    }
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if let Some((_, extension)) = file.rsplit_once('.') {
        return extension.eq_ignore_ascii_case("shx");
    }
    ttf::find(name).is_none()
}

/// One laid-out run of text: strokes in local coordinates (baseline at y = 0, x from 0).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub strokes: Vec<Vec<Vec2>>,
    pub width: f64,
}

/// Replace `%%` control codes: `%%d` degree, `%%p` plus/minus, `%%c` diameter, `%%%` percent,
/// `%%nnn` character code, and `\U+XXXX` Unicode escapes. Underline/overline toggles (`%%u`,
/// `%%o`) are returned as flags per character.
pub fn decode_controls(text: &str) -> Vec<(char, bool, bool)> {
    let mut out = Vec::with_capacity(text.len());
    let mut under = false;
    let mut over = false;
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let character = chars.get(index).copied().unwrap_or(' ');
        // `\U+XXXX`: a Unicode character by its code.
        if character == '\\'
            && let Some(u) = unicode_escape(&chars, index)
        {
            out.push((u, under, over));
            index += 7;
            continue;
        }
        if let Some(len) = percent_code_len(&chars, index) {
            let code = chars.get(index + 2).copied().unwrap_or(' ');
            match code.to_ascii_lowercase() {
                'd' => out.push(('°', under, over)),
                'p' => out.push(('±', under, over)),
                'c' => out.push(('⌀', under, over)),
                '%' => out.push(('%', under, over)),
                'u' => under = !under,
                'o' => over = !over,
                digit if digit.is_ascii_digit() => {
                    let digits: String = chars.iter().skip(index + 2).take(len - 2).collect();
                    let codepoint: u32 = digits.parse().unwrap_or(32);
                    out.push((char::from_u32(codepoint).unwrap_or('?'), under, over));
                }
                _ => out.push(('%', under, over)),
            }
            index += len;
            continue;
        }
        out.push((character, under, over));
        index += 1;
    }
    out
}

/// Characters of the `%%` code at `chars[i]` that [`decode_controls`] reads as one token: three
/// for `%%d`, `%%p`, `%%c`, `%%%`, `%%u`, `%%o`, two plus the digits for `%%nnn`, and one (the
/// first `%` alone) for `%%` before anything else. `None`: no `%%` there.
pub(crate) fn percent_code_len(chars: &[char], i: usize) -> Option<usize> {
    if chars.get(i) != Some(&'%') || chars.get(i + 1) != Some(&'%') {
        return None;
    }
    Some(match chars.get(i + 2).map(char::to_ascii_lowercase) {
        Some('d' | 'p' | 'c' | '%' | 'u' | 'o') => 3,
        Some(digit) if digit.is_ascii_digit() => 2 + chars.iter().skip(i + 2).take(3).take_while(|c| c.is_ascii_digit()).count(),
        _ => 1,
    })
}

/// Characters a font may show in place of `c` when it lacks it, best first: the diameter sign
/// (`%%c`, U+2300), which many TrueType fonts lack, as the empty set (U+2205, what some files
/// store it as) or Ø (U+00D8, in every Latin font). All three read as the diameter sign in
/// drawing text, and any of them beats the font's missing-glyph box (#1608).
pub fn substitutes(c: char) -> &'static [char] {
    match c {
        '⌀' => &['∅', 'Ø'],
        '∅' => &['⌀', 'Ø'],
        _ => &[],
    }
}

/// The character of a `\U+XXXX` escape (four hex digits) starting at `chars[i]`.
pub(crate) fn unicode_escape(chars: &[char], i: usize) -> Option<char> {
    if chars.get(i) != Some(&'\\') || !matches!(chars.get(i + 1), Some('U' | 'u')) || chars.get(i + 2) != Some(&'+') {
        return None;
    }
    let hex: String = chars.get(i + 3..i + 7)?.iter().collect();
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    char::from_u32(u32::from_str_radix(&hex, 16).ok()?)
}

/// Advance width of one character at height 1 and width factor 1.
pub fn char_advance(c: char) -> f64 {
    match stroke::glyph(c) {
        Some((w, _)) => (w + stroke::GAP) / stroke::CAP,
        None if c.is_whitespace() => (2.4 + stroke::GAP) / stroke::CAP,
        None => (4.0 + stroke::GAP) / stroke::CAP,
    }
}

pub use cadcraft_geom::is_wide;

/// Where a CJK font's ideographic em box starts below the baseline, in em: the common value
/// (fonts put the box from -0.12 em to 0.88 em).
const IDEOGRAPHIC_DESCENT: f64 = 0.12;

/// How the stroke font draws a fallback glyph of `c` at height `h`: its origin's height above
/// the baseline and the scale of its font units (at 1000 per em). Wide characters fill a square
/// cell from the baseline to the text height, as a big font's do in AutoCAD-style SHX text,
/// so CJK text keeps the size and spacing its drawing was laid out with; other characters are
/// sized like TrueType text (cap height = text height).
fn stroke_fallback_metrics(g: &ttf::GlyphOutline, c: char, h: f64) -> (f64, f64) {
    if is_wide(c) { (IDEOGRAPHIC_DESCENT * h, h / 1000.0) } else { (0.0, h / g.cap) }
}

/// Whether the stroke font draws `c` from a fallback font.
pub(crate) fn draws_fallback(c: char) -> bool {
    stroke::glyph(c).is_none() && !c.is_whitespace() && ttf::fallback_glyph(c).is_some()
}

/// Advance of `c` in the stroke font at height `h` and width factor `wf`; characters the
/// stroke font lacks take a fallback font's advance when one has them.
fn stroke_advance(c: char, h: f64, wf: f64) -> f64 {
    if bidi::is_format_control(c) {
        return 0.0;
    }
    if stroke::glyph(c).is_none()
        && !c.is_whitespace()
        && let Some(g) = ttf::fallback_glyph(c)
    {
        return g.advance * stroke_fallback_metrics(&g, c, h).1 * wf;
    }
    char_advance(c) * h * wf
}

/// Shape a single line in the stroke font at `height`, with `width_factor` and `oblique`
/// (radians). Characters the stroke font lacks are drawn from an installed font that has them
/// (glyph outlines, sized like TrueType text), else as a missing-glyph box.
pub fn shape_stroke(s: &str, height: f64, width_factor: f64, oblique: f64) -> Shaped {
    shape_stroke_dir(s, height, width_factor, oblique, None)
}

/// [`shape_stroke`] in the direction `base_rtl` (`None`: that of the line's first strong
/// character).
pub fn shape_stroke_dir(text: &str, height: f64, width_factor: f64, oblique: f64, base_rtl: Option<bool>) -> Shaped {
    let normalized_height = if height.is_finite() && height > 0.0 { height } else { 1.0 };
    let scale_x = if width_factor.is_finite() && width_factor.abs() > 1e-6 { width_factor } else { 1.0 };
    let stroke_scale = normalized_height / stroke::CAP;
    let shear = oblique.tan().clamp(-10.0, 10.0);
    let mut out = Shaped::default();
    let mut pen_x = 0.0;
    let mut under_start: Option<f64> = None;
    let mut over_start: Option<f64> = None;
    let mut gap = stroke::GAP * stroke_scale * scale_x;
    // Retained fallback-outline points over the line, as the TrueType path caps them: a short string
    // repeating one detailed glyph would otherwise copy its outline per occurrence.
    let mut points_left = ttf::MAX_SHAPED_POINTS;
    // The span of the last letter, which a combining mark from a fallback font is drawn on.
    let mut base: Option<(f64, f64)> = None;
    // The simple path lays a line out left to right: one asked to run right to left goes through
    // the bidi path even without right-to-left letters.
    if (complex::needed(text) || base_rtl == Some(true))
        && let Some(sh) = complex::shape(None, text, normalized_height, scale_x, oblique, base_rtl)
    {
        return sh;
    }
    for (character, under, over) in decode_controls(text) {
        if bidi::is_format_control(character) {
            continue;
        }
        let mut adv = char_advance(character) * normalized_height * scale_x;
        let letter_gap = gap;
        gap = stroke::GAP * stroke_scale * scale_x;
        // A combining mark from a fallback font is drawn on the letter before it, centred or at
        // the side its combining class gives it (`ttf::mark_x`), and takes no width: its font's
        // advance and ink position assume its own letters.
        let mut on_base = None;
        match stroke::glyph(character) {
            Some((_, spec)) => draw_stroke_glyph(&mut out, spec, pen_x, stroke_scale, scale_x, shear),
            None if !character.is_whitespace() => match ttf::fallback_glyph(character) {
                Some(glyph) => {
                    let (origin_y, scale) = stroke_fallback_metrics(&glyph, character, normalized_height);
                    on_base = base.filter(|_| bidi::is_mark(character));
                    let x = on_base.map_or(pen_x, |b| ttf::mark_origin_x(&glyph, character, b, scale, scale_x));
                    let contours = match points_left.checked_sub(glyph.points) {
                        Some(rest) => {
                            points_left = rest;
                            ttf::place_glyph_at(&glyph, Vec2::new(x, origin_y), scale, scale_x, shear)
                        }
                        None => Vec::new(),
                    };
                    if !contours.is_empty() {
                        out.push_glyph(
                            contours,
                            ttf::text_glyph_at(&glyph, character, Vec2::new(x + origin_y * shear, origin_y), scale, scale_x, shear),
                        );
                    }
                    (adv, gap) = if on_base.is_some() { (0.0, letter_gap) } else { (glyph.advance * scale * scale_x, 0.0) };
                }
                None => missing_glyph_box(&mut out, pen_x, normalized_height, stroke_scale * scale_x),
            },
            None => {}
        }
        // A mark drawn on its letter leaves the pen, and any underline or overline, where the
        // letter left them.
        if on_base.is_some() {
            continue;
        }
        // Decorations.
        match (under, under_start) {
            (true, None) => under_start = Some(pen_x),
            (false, Some(sx)) => {
                out.strokes.push(vec![Vec2::new(sx, -normalized_height * 0.2), Vec2::new(pen_x, -normalized_height * 0.2)]);
                under_start = None;
            }
            _ => {}
        }
        match (over, over_start) {
            (true, None) => over_start = Some(pen_x),
            (false, Some(sx)) => {
                out.strokes.push(vec![Vec2::new(sx, normalized_height * 1.2), Vec2::new(pen_x, normalized_height * 1.2)]);
                over_start = None;
            }
            _ => {}
        }
        if !bidi::is_mark(character) {
            base = Some((pen_x, pen_x + adv - gap));
        }
        pen_x += adv;
    }
    // The stroke font's gap after the last character isn't part of the line; a fallback glyph
    // has none.
    let end = (pen_x - gap).max(0.0);
    if let Some(sx) = under_start {
        out.strokes.push(vec![Vec2::new(sx, -normalized_height * 0.2), Vec2::new(end, -normalized_height * 0.2)]);
    }
    if let Some(sx) = over_start {
        out.strokes.push(vec![Vec2::new(sx, normalized_height * 1.2), Vec2::new(end, normalized_height * 1.2)]);
    }
    out.width = end;
    out
}

/// Draw stroke-font glyph `spec` with its left edge at `x` (`sc` = text height / cap height).
pub(crate) fn draw_stroke_glyph(out: &mut Shaped, spec: &str, x: f64, sc: f64, wf: f64, shear: f64) {
    for st in stroke::strokes(spec) {
        let pts: Vec<Vec2> = st.iter().map(|(gx, gy)| Vec2::new(x + (gx * sc * wf) + gy * sc * shear, gy * sc)).collect();
        if pts.len() == 1 {
            if let Some(p) = pts.first() {
                out.strokes.push(vec![*p, *p + Vec2::new(sc * 0.2, 0.0)]);
            }
        } else {
            out.strokes.push(pts);
        }
    }
}

/// Number of polyline vertices [`draw_stroke_glyph`] appends for `spec` (a one-point stroke
/// expands to a short two-point dash).
pub(crate) fn stroke_glyph_points(spec: &str) -> usize {
    stroke::strokes(spec).iter().map(|st| if st.len() == 1 { 2 } else { st.len() }).sum()
}

/// Draw `c` in the built-in stroke font at pen position `x` (`h` = text height), as SHX text
/// draws it: what TrueType text shows for a character neither its face nor any fallback font
/// has, instead of the face's missing-glyph box (few fonts have `⌀`, the `%%c` sign). Returns
/// the character's advance, or `None` when the stroke font lacks it too or it is whitespace
/// (which keeps the face's own advance); geometry is skipped
/// once `points_left` would be exceeded while keeping the advance.
pub(crate) fn draw_stroke_stand_in(out: &mut Shaped, c: char, x: f64, h: f64, wf: f64, shear: f64, points_left: &mut usize) -> Option<f64> {
    let advance = stroke_stand_in_advance(c, h, wf)?;
    let (_, spec) = stroke::glyph(c)?;
    if let Some(rest) = points_left.checked_sub(stroke_glyph_points(spec)) {
        *points_left = rest;
        draw_stroke_glyph(out, spec, x, h / stroke::CAP, wf, shear);
    }
    Some(advance)
}

/// The advance [`draw_stroke_stand_in`] gives `c`, or `None` when the stroke font lacks it or it
/// is whitespace.
pub(crate) fn stroke_stand_in_advance(c: char, h: f64, wf: f64) -> Option<f64> {
    (!c.is_whitespace() && stroke::glyph(c).is_some()).then(|| char_advance(c) * h * wf)
}

/// A character no font has: a small box, like a missing-glyph rectangle (`k` = text height /
/// cap height × width factor).
fn missing_glyph_box(out: &mut Shaped, x: f64, h: f64, k: f64) {
    let w = 4.0 * k;
    out.strokes.push(vec![Vec2::new(x, 0.0), Vec2::new(x + w, 0.0), Vec2::new(x + w, h), Vec2::new(x, h), Vec2::new(x, 0.0)]);
}

/// Whether `stroke` is a [`missing_glyph_box`]: closed, with level and upright sides only (a dot
/// of the stroke font is a closed stroke of as many points, with slanted sides).
#[cfg(test)]
pub(crate) fn is_missing_glyph_box(stroke: &[Vec2]) -> bool {
    let straight = |w: &[Vec2]| (w[0].x - w[1].x).abs() < 1e-9 || (w[0].y - w[1].y).abs() < 1e-9;
    stroke.len() == 5 && stroke.first() == stroke.last() && stroke.windows(2).all(straight)
}

/// Lay out a single line at `height`, with `width_factor` and `oblique` (radians), in the
/// stroke font (fallback glyphs become closed outlines).
pub fn layout_line(s: &str, height: f64, width_factor: f64, oblique: f64) -> Run {
    let sh = shape_stroke(s, height, width_factor, oblique);
    let mut strokes = sh.strokes;
    strokes.extend(sh.glyphs.into_iter().flatten());
    Run { strokes, width: sh.width }
}

/// Width of a line without building strokes.
pub fn line_width(s: &str, height: f64, width_factor: f64) -> f64 {
    if complex::needed(s) {
        let h = if height.is_finite() && height > 0.0 { height } else { 1.0 };
        let wf = if width_factor.is_finite() && width_factor.abs() > 1e-6 { width_factor } else { 1.0 };
        if let Some(sh) = complex::shape(None, s, h, wf, 0.0, None) {
            return sh.width;
        }
    }
    let (mut n, mut last, mut based) = (0.0, None, false);
    for (c, _, _) in decode_controls(s) {
        // A combining mark from a fallback font after a letter takes no width (`shape_stroke`).
        if bidi::is_format_control(c) || (based && bidi::is_mark(c) && draws_fallback(c)) {
            continue;
        }
        n += stroke_advance(c, height, width_factor);
        last = Some(c);
        based |= !bidi::is_mark(c);
    }
    // The stroke font's gap after the last character isn't part of the line; a fallback glyph
    // has none.
    let gap = if last.is_some_and(draws_fallback) { 0.0 } else { stroke::GAP / stroke::CAP * height * width_factor };
    (n - gap).max(0.0)
}

/// Width of the gap MTEXT leaves between two words. Words are measured without their trailing
/// letter gap, so the stroke font's gap is added on both sides of the space, as TEXT lays it out.
pub fn space_width(font: &TextFont, height: f64, width_factor: f64) -> f64 {
    if let TextFont::Outline(face) = font
        && let Some(w) = ttf::width(face, " ", height, width_factor)
    {
        return w;
    }
    if let TextFont::Shx(t) = font {
        return shx::width(t, " ", height, width_factor);
    }
    stroke_advance(' ', height, width_factor) + stroke::GAP / stroke::CAP * height * width_factor
}

/// The font a piece of text is set in: the built-in stroke font, an installed TrueType /
/// OpenType face (outlines) or the user's SHX fonts (a main font and a big font). Whichever,
/// characters the font lacks come from a fallback font.
#[derive(Clone, Debug, Default)]
pub enum TextFont {
    #[default]
    Stroke,
    Outline(ttf::Face),
    Shx(std::sync::Arc<shx::ShxText>),
}

impl TextFont {
    /// Resolve a text style font name (no big font, horizontal): see [`TextFont::resolve_style`].
    pub fn resolve(name: &str) -> TextFont {
        TextFont::resolve_style(name, "", false)
    }

    /// Resolve a text style's fonts: an installed TTF/OTF/TTC when `font` names one; else the
    /// SHX font and big font when found ([`shx::find`]), a missing one replaced by the FONTALT
    /// font ([`ttf::font_alt`], which may name both: `simplex.shx,bigfont.shx`); else FONTALT
    /// as a TrueType font; else the stroke font (which also draws the characters a missing big
    /// font would have). `vertical` is the style's vertical flag, honoured by fonts made for it.
    pub fn resolve_style(font: &str, big_font: &str, vertical: bool) -> TextFont {
        if let Some(f) = ttf::find(font) {
            return TextFont::Outline(f);
        }
        let n = font.trim();
        let builtin = n.is_empty() || n.eq_ignore_ascii_case(BUILTIN_FONT);
        let alt = ttf::font_alt();
        let (alt_main, alt_big) = alt.split_once(',').map_or((alt.as_str(), ""), |(a, b)| (a.trim(), b.trim()));
        let main = if builtin { None } else { shx::find(n).or_else(|| shx::find(alt_main)) };
        let (big, big_name) = match big_font.trim() {
            "" => (None, ""),
            b => match shx::find(b) {
                Some(f) => (Some(f), b),
                None => (shx::find(alt_big), alt_big),
            },
        };
        if main.is_some() || big.is_some() {
            return TextFont::Shx(std::sync::Arc::new(shx::ShxText::new(main, big, big_name, vertical)));
        }
        if builtin {
            return TextFont::Stroke;
        }
        ttf::find_alt(alt_main).map_or(TextFont::Stroke, TextFont::Outline)
    }
    pub fn is_outline(&self) -> bool {
        matches!(self, TextFont::Outline(_))
    }
    /// Whether the text is drawn with SHX fonts.
    pub fn is_shx(&self) -> bool {
        matches!(self, TextFont::Shx(_))
    }
}

/// Shaped text in local or world coordinates: open strokes (stroke-font glyphs, underlines,
/// fraction bars) and closed glyph outlines grouped per glyph (fill each group even-odd).
/// Outline glyphs also come as [`TextGlyph`]s, for output that keeps text as text (PDF).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shaped {
    pub strokes: Vec<Vec<Vec2>>,
    pub glyphs: Vec<Vec<Vec<Vec2>>>,
    pub width: f64,
    /// The outline glyphs as font glyphs: which face and glyph each of [`Shaped::glyphs`] is,
    /// and where it sits.
    pub text: Vec<TextGlyph>,
}

/// A glyph of an installed outline font, placed: its outline is `Shaped::glyphs[outline]`.
/// Point `(u, v)` of the glyph in em units (1000 font units per em, as PDF glyph space) lands
/// at `origin + x * u / 1000 + y * v / 1000`.
#[derive(Clone, Debug, PartialEq)]
pub struct TextGlyph {
    pub face: ttf::Face,
    /// Glyph id in the face.
    pub gid: u16,
    /// The character it shows.
    pub ch: char,
    /// Index of its outline in [`Shaped::glyphs`].
    pub outline: usize,
    /// The glyph origin (on the baseline).
    pub origin: Vec2,
    /// One em along the baseline (width factor applied).
    pub x: Vec2,
    /// One em up (obliquing applied).
    pub y: Vec2,
}

impl Shaped {
    /// Add a glyph outline and, when it is a font glyph, its [`TextGlyph`] (one per character it
    /// shows: a ligature shows several). An empty outline is retained only when text metadata
    /// needs its slot.
    pub(crate) fn push_glyph(&mut self, contours: Vec<Vec<Vec2>>, text: impl IntoIterator<Item = TextGlyph>) {
        let (outline, before) = (self.glyphs.len(), self.text.len());
        self.text.extend(text.into_iter().map(|t| TextGlyph { outline, ..t }));
        if contours.is_empty() && self.text.len() == before {
            return;
        }
        self.glyphs.push(contours);
    }
    /// Apply a point transform to every vertex (an affine map: text glyphs keep their axes).
    pub fn map(&mut self, f: impl Fn(Vec2) -> Vec2) {
        for t in &mut self.text {
            let o = f(t.origin);
            t.x = f(t.origin + t.x) - o;
            t.y = f(t.origin + t.y) - o;
            t.origin = o;
        }
        for s in &mut self.strokes {
            for p in s.iter_mut() {
                *p = f(*p);
            }
        }
        for g in &mut self.glyphs {
            for c in g.iter_mut() {
                for p in c.iter_mut() {
                    *p = f(*p);
                }
            }
        }
    }
    /// Append another shaped piece (already in the same coordinates).
    pub fn extend(&mut self, other: Shaped) {
        let base = self.glyphs.len();
        self.text.extend(other.text.into_iter().map(|t| TextGlyph { outline: t.outline + base, ..t }));
        self.strokes.extend(other.strokes);
        self.glyphs.extend(other.glyphs);
    }
    pub fn is_empty(&self) -> bool {
        self.strokes.is_empty() && self.glyphs.is_empty()
    }
    /// All geometry as polylines (outlines become closed polylines).
    pub fn outlines(&self) -> Vec<Vec<Vec2>> {
        let mut v = self.strokes.clone();
        v.extend(self.glyphs.iter().flatten().cloned());
        v
    }
}

/// Underline / overline strokes from per-character spans `(x0, x1, underline, overline)`.
pub(crate) fn decorations(spans: &[(f64, f64, bool, bool)], h: f64) -> Vec<Vec<Vec2>> {
    let mut out = Vec::new();
    for (which, y) in [(0usize, -h * 0.2), (1usize, h * 1.2)] {
        let mut start: Option<f64> = None;
        let mut end = 0.0;
        for (x0, x1, u, o) in spans {
            let on = if which == 0 { *u } else { *o };
            match (on, start) {
                (true, None) => {
                    start = Some(*x0);
                    end = *x1;
                }
                (true, Some(_)) => end = *x1,
                (false, Some(sx)) => {
                    out.push(vec![Vec2::new(sx, y), Vec2::new(end, y)]);
                    start = None;
                }
                (false, None) => {}
            }
        }
        if let Some(sx) = start {
            out.push(vec![Vec2::new(sx, y), Vec2::new(end, y)]);
        }
    }
    out
}

/// Shape one line in `font` (baseline at y = 0, x from 0). TrueType fonts that fail to parse
/// fall back to the stroke font.
pub fn shape_line(font: &TextFont, s: &str, height: f64, width_factor: f64, oblique: f64) -> Shaped {
    shape_line_dir(font, s, height, width_factor, oblique, None)
}

/// [`shape_line`] in the direction `base_rtl` (`None`: that of the line's first strong
/// character).
pub fn shape_line_dir(font: &TextFont, s: &str, height: f64, width_factor: f64, oblique: f64, base_rtl: Option<bool>) -> Shaped {
    if let TextFont::Outline(face) = font
        && let Some(sh) = ttf::shape_dir(face, s, height, width_factor, oblique, base_rtl)
    {
        return sh;
    }
    if let TextFont::Shx(t) = font {
        return shx::shape(t, s, height, width_factor, oblique);
    }
    shape_stroke_dir(s, height, width_factor, oblique, base_rtl)
}

/// Single-line TEXT (and attributes) runs left to right, as `AutoCAD` lays it out: neutral
/// characters before a right-to-left word ("- " in "- פרוייקט") stay on its left (#2500).
const TEXT_BASE_RTL: Option<bool> = Some(false);

/// Width of one line in `font`.
pub fn text_width(font: &TextFont, s: &str, height: f64, width_factor: f64) -> f64 {
    if let TextFont::Outline(face) = font
        && let Some(w) = ttf::width(face, s, height, width_factor)
    {
        return w;
    }
    if let TextFont::Shx(t) = font {
        return shx::width(t, s, height, width_factor);
    }
    line_width(s, height, width_factor)
}

/// Horizontal / vertical alignment for single-line text (matches DXF 72/73 semantics).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    /// Fit between two points, scaling height.
    Aligned,
    /// Centred horizontally and vertically.
    Middle,
    /// Fit between two points, scaling width.
    Fit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VAlign {
    #[default]
    Baseline,
    Bottom,
    Middle,
    Top,
}

/// Single-line text placement: insertion, alignment, rotation and the text style's
/// generation flags. Shared by the stroke and TrueType fonts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextParams {
    pub insert: Vec2,
    pub align_pt: Option<Vec2>,
    pub height: f64,
    pub rotation: f64,
    pub width_factor: f64,
    pub oblique: f64,
    pub h: Align,
    pub v: VAlign,
    /// Mirrored in X (text style "Backwards").
    pub backwards: bool,
    /// Mirrored in Y (text style "Upside down").
    pub upside_down: bool,
}

impl TextParams {
    pub fn new(insert: Vec2, height: f64) -> Self {
        TextParams {
            insert,
            align_pt: None,
            height,
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            h: Align::Left,
            v: VAlign::Baseline,
            backwards: false,
            upside_down: false,
        }
    }
    /// Centred on `p` both ways (dimension and table text).
    pub fn centered(p: Vec2, height: f64, rotation: f64) -> Self {
        TextParams { align_pt: Some(p), rotation, h: Align::Middle, v: VAlign::Middle, ..TextParams::new(p, height) }
    }
}

/// Where a single-line TEXT's baseline starts (the left end of its first character's baseline),
/// in world coordinates: what DXF/DWG store as a justified text's insertion point (group 10),
/// computed from its alignment point (group 11) and its width in `font`.
pub fn baseline_start(font: &TextFont, s: &str, p: &TextParams) -> Vec2 {
    let (origin, local, rot, mirror) = frame(font, s, p);
    origin + Vec2::new(local.x * mirror.x, local.y * mirror.y).rotate(rot)
}

/// How far below the baseline a bottom-justified text's alignment point lies: a third of the
/// height for the stroke font (as `AutoCAD` places it with SHX fonts), the face's descent for an
/// outline font (#2229).
fn bottom_depth(font: &TextFont, height: f64) -> f64 {
    match font {
        TextFont::Outline(face) => ttf::descent_ratio(face).map_or(height / 3.0, |r| r * height),
        // AutoCAD places it a third of the height down with SHX fonts.
        TextFont::Stroke | TextFont::Shx(_) => height / 3.0,
    }
}

/// The vertical middle of shaped text's ink (its strokes and outlines), above the baseline;
/// `None` when it draws nothing. A Middle (M) text is centred there: `AutoCAD` centres it on the
/// string's own extents, descenders included, not at half the height (#2229).
fn ink_middle(sh: &Shaped) -> Option<f64> {
    let ys = sh.strokes.iter().flatten().chain(sh.glyphs.iter().flatten().flatten()).map(|q| q.y).filter(|y| y.is_finite());
    let (lo, hi) = ys.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), y| (lo.min(y), hi.max(y)));
    (lo <= hi).then_some(f64::midpoint(lo, hi))
}

/// Where a justified line starts and ends, from its baseline start: for horizontal SHX text the
/// left and right edges of its ink, for other fonts (and a line that draws nothing) 0 and its shaped
/// width. The left edge is not 0 in a font whose glyphs keep a left bearing, and is negative where a
/// glyph leans back over its start.
///
/// `AutoCAD` justifies SHX text by its ink: the space after the last character, a part of its
/// advance, is not counted. No documentation says so; the points stored for the centred, middle and
/// right-justified texts of Autodesk's sample drawings (`plot_screening_and_fill_patterns.dwg` is
/// one) lie where this rule puts them.
fn justify_ends(font: &TextFont, sh: &Shaped) -> (f64, f64) {
    if matches!(font, TextFont::Shx(t) if !t.vertical) {
        let xs = sh.strokes.iter().flatten().chain(sh.glyphs.iter().flatten().flatten()).map(|q| q.x).filter(|x| x.is_finite());
        let (left, right) = xs.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, r), x| (l.min(x), r.max(x)));
        if left <= right {
            return (left, right);
        }
    }
    (0.0, sh.width)
}

/// How long a line is between the two points of Aligned or Fit text, at `height` and
/// `width_factor`: from its baseline start to where a right-justified line ends ([`justify_ends`]).
/// It is measured upright: the lean of obliqued text goes past the second point. ezdxf's
/// `examples_dxf/text_fonts.dxf` and `text_stacked_shx_font.dxf` store Fit and Aligned txt.shx text
/// so. Vertical SHX text is measured with its lean (`oblique`, radians): its width is how far its
/// strokes reach.
pub fn fit_width(font: &TextFont, s: &str, height: f64, width_factor: f64, oblique: f64) -> f64 {
    let oblique = if matches!(font, TextFont::Shx(t) if t.vertical) { oblique } else { 0.0 };
    let sh = shape_line_dir(font, s, height, width_factor, oblique, TEXT_BASE_RTL);
    let (_, right) = justify_ends(font, &sh);
    if right > 0.0 { right } else { sh.width }
}

/// The offset of a line's baseline start from its alignment point, for justification `h`/`v`.
fn justify_offset(font: &TextFont, sh: &Shaped, height: f64, h: Align, v: VAlign) -> Vec2 {
    let (left, right) = justify_ends(font, sh);
    let dx = match h {
        Align::Left | Align::Aligned | Align::Fit => 0.0,
        Align::Center | Align::Middle => -f64::midpoint(left, right),
        Align::Right => -right,
    };
    let dy = match (h, v) {
        (Align::Middle, _) => -ink_middle(sh).unwrap_or(height / 2.0),
        (_, VAlign::Baseline) => 0.0,
        (_, VAlign::Bottom) => bottom_depth(font, height),
        (_, VAlign::Middle) => -height / 2.0,
        (_, VAlign::Top) => -height,
    };
    Vec2::new(dx, dy)
}

/// How [`place`] puts a line in the world: the point it is placed by, the offset of its baseline
/// start from that point (along the text), its rotation and its mirroring (backwards, upside
/// down). Aligned and fit text are placed by their insertion point.
fn frame(font: &TextFont, s: &str, p: &TextParams) -> (Vec2, Vec2, f64, Vec2) {
    let height = if p.height > 0.0 && p.height.is_finite() { p.height } else { 1.0 };
    let rot = if p.rotation.is_finite() { p.rotation } else { 0.0 };
    if matches!(p.h, Align::Aligned | Align::Fit) {
        let rot = p.align_pt.map_or(rot, |p2| p.insert.angle_to(p2));
        return (p.insert, Vec2::ZERO, rot, Vec2::new(1.0, 1.0));
    }
    let sh = shape_line_dir(font, s, height, p.width_factor, p.oblique, TEXT_BASE_RTL);
    let origin = match (p.h, p.v) {
        (Align::Left, VAlign::Baseline) => p.insert,
        _ => p.align_pt.unwrap_or(p.insert),
    };
    let mirror = Vec2::new(if p.backwards { -1.0 } else { 1.0 }, if p.upside_down { -1.0 } else { 1.0 });
    (origin, justify_offset(font, &sh, height, p.h, p.v), rot, mirror)
}

/// Resolve Aligned/Fit dimensions with the same shaping direction as [`place`].
/// Missing, coincident or nonfinite points leave the parameters unchanged.
pub fn fit_params(font: &TextFont, s: &str, p: &TextParams) -> TextParams {
    let mut fitted = *p;
    if !matches!(p.h, Align::Aligned | Align::Fit) {
        return fitted;
    }
    let Some(second) = p.align_pt else { return fitted };
    let distance = p.insert.dist(second);
    if !distance.is_finite() || distance <= 1e-12 {
        return fitted;
    }
    fitted.rotation = p.insert.angle_to(second);
    let height = if p.height > 0.0 && p.height.is_finite() { p.height } else { 1.0 };
    let width = fit_width(font, s, height, p.width_factor, p.oblique);
    if width.is_finite() && width > 1e-12 {
        let scale = distance / width;
        if p.h == Align::Aligned {
            fitted.height = height * scale;
        } else {
            fitted.width_factor *= scale;
        }
    }
    fitted
}

/// The shear the shapers keep (`tan` of the oblique angle, either way): text leans no further than this.
const SHEAR_LIMIT: f64 = 10.0;
/// The shear [`place_leaning`] gives text in all: a matrix may lean text a long way, a hostile one further than
/// anything can draw.
const LEANING_LIMIT: f64 = 1e6;

/// The shear `oblique` asks for beyond what the shapers keep, within [`LEANING_LIMIT`]: what [`place_leaning`]
/// adds to the shaped geometry. 0 for an angle whose shear is within [`SHEAR_LIMIT`] and for one that isn't an angle.
fn excess_shear(oblique: f64) -> f64 {
    let shear = oblique.tan();
    if !shear.is_finite() {
        return 0.0;
    }
    let shear = shear.clamp(-LEANING_LIMIT, LEANING_LIMIT);
    shear - shear.clamp(-SHEAR_LIMIT, SHEAR_LIMIT)
}

/// Place a single-line TEXT in world coordinates with any font. Returns the shaped text and its
/// bounding box.
pub fn place(font: &TextFont, s: &str, p: &TextParams) -> (Shaped, Bounds2) {
    place_with(font, s, p, false)
}

/// [`place`] for text that a transform leans further than ordinary text may lean (the proxy graphics of an OLE
/// object in a turned frame): the shapers clamp the shear of `oblique` to ±10, and what lies beyond is applied to
/// the shaped geometry, about the baseline and before the rotation. Text within the limit is placed as [`place`]
/// does.
pub fn place_leaning(font: &TextFont, s: &str, p: &TextParams) -> (Shaped, Bounds2) {
    place_with(font, s, p, true)
}

fn place_with(font: &TextFont, s: &str, p: &TextParams, leaning: bool) -> (Shaped, Bounds2) {
    let fitted = fit_params(font, s, p);
    let p = &fitted;
    let height = if p.height > 0.0 && p.height.is_finite() { p.height } else { 1.0 };
    let rot = if p.rotation.is_finite() { p.rotation } else { 0.0 };
    let insert = p.insert;
    let mut sh = shape_line_dir(font, s, height, p.width_factor, p.oblique, TEXT_BASE_RTL);
    let width = sh.width;
    // Every justification but baseline-left (and aligned/fit, which span both points) is placed by
    // its alignment point (DXF group 11); the insertion point (group 10) is then a computed point.
    let origin = match (p.h, p.v) {
        (Align::Left, VAlign::Baseline) | (Align::Aligned | Align::Fit, _) => insert,
        _ => p.align_pt.unwrap_or(insert),
    };
    let local = justify_offset(font, &sh, height, p.h, p.v);
    let (mx, my) = (if p.backwards { -1.0 } else { 1.0 }, if p.upside_down { -1.0 } else { 1.0 });
    let excess = if leaning { excess_shear(p.oblique) } else { 0.0 };
    let xf = |q: Vec2| {
        let l = Vec2::new(q.x + q.y * excess, q.y) + local;
        origin + Vec2::new(l.x * mx, l.y * my).rotate(rot)
    };
    sh.map(xf);
    let depth = bottom_depth(font, height);
    let bb = Bounds2::from_points([Vec2::new(0.0, -depth), Vec2::new(width, -depth), Vec2::new(width, height), Vec2::new(0.0, height)].map(xf));
    (sh, bb)
}

/// Place a single-line TEXT in world coordinates with the stroke font. Returns strokes and the
/// text's bounding box.
#[allow(clippy::too_many_arguments)]
pub fn place_text(
    s: &str,
    insert: Vec2,
    align_pt: Option<Vec2>,
    height: f64,
    rotation: f64,
    width_factor: f64,
    oblique: f64,
    h: Align,
    v: VAlign,
) -> (Vec<Vec<Vec2>>, Bounds2) {
    let p = TextParams { insert, align_pt, height, rotation, width_factor, oblique, h, v, backwards: false, upside_down: false };
    let (sh, bb) = place(&TextFont::Stroke, s, &p);
    (sh.strokes, bb)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No glyph inks past its advance (the text boxes of cadcraft-doc count on
    /// it): a typo that draws past another character's place fails here.
    #[test]
    fn no_glyph_inks_past_its_advance() {
        let inked_past: Vec<char> = (0x20u32..=0x2FFF)
            .filter_map(char::from_u32)
            .filter_map(|c| {
                let (width, strokes) = stroke::glyph(c)?;
                let max_x = stroke::strokes(strokes).iter().flatten().map(|p| p.0).fold(0.0, f64::max);
                (max_x > width).then_some(c)
            })
            .collect();
        assert!(inked_past.is_empty(), "{inked_past:?}");
    }

    /// Relational invariants between glyph advances and outlines, so widening
    /// or reshaping one glyph cannot pass merely by staying inside the grid
    /// bounds checked above. These assert relationships (equal/shared/widest/
    /// narrowest), not the calibrated measurements themselves.
    #[test]
    fn glyph_advances_and_outlines_keep_their_relationships() {
        let advance = |c: char| stroke::glyph(c).unwrap().0;
        let points = |c: char| stroke::strokes(stroke::glyph(c).unwrap().1).into_iter().flatten().collect::<Vec<_>>();
        let max_y = |c: char| points(c).iter().map(|p| p.1).fold(f64::MIN, f64::max);
        let min_y = |c: char| points(c).iter().map(|p| p.1).fold(f64::MAX, f64::min);

        // Tabular figures: every digit shares one advance, '1' included
        // (Hershey Simplex figures are tabular).
        for d in "123456789".chars() {
            assert_eq!(advance(d), advance('0'), "digit {d} advance differs from '0'");
        }

        // M and W are equal, and at least as wide as every other capital.
        assert_eq!(advance('M'), advance('W'));
        for c in 'A'..='Z' {
            if c != 'M' && c != 'W' {
                assert!(advance('M') >= advance(c), "'M' narrower than {c}");
            }
        }

        // Flat-topped capitals share the cap height; no capital but Q descends
        // below the baseline, and no digit does.
        let cap = max_y('H');
        for c in "EFI".chars() {
            assert_eq!(max_y(c), cap, "{c} does not reach the cap height 'H' reaches");
        }
        for c in 'A'..='Z' {
            if c != 'Q' {
                assert!(min_y(c) >= 0.0, "capital {c} descends below the baseline");
            }
        }
        for c in '0'..='9' {
            assert!(min_y(c) >= 0.0, "digit {c} descends below the baseline");
        }

        // Lowercase letters do not descend except the descender letters.
        for c in 'a'..='z' {
            if !"gjpqy".contains(c) {
                assert!(min_y(c) >= 0.0, "lowercase {c} descends below the baseline");
            }
        }

        // 'i' is the narrowest lowercase letter; 'm' or 'w' is the widest.
        let lowercase_advances: Vec<f64> = ('a'..='z').map(advance).collect();
        let narrowest = lowercase_advances.iter().cloned().fold(f64::MAX, f64::min);
        let widest = lowercase_advances.iter().cloned().fold(f64::MIN, f64::max);
        assert_eq!(advance('i'), narrowest, "'i' is not the narrowest lowercase letter");
        assert!(advance('m') == widest || advance('w') == widest, "neither 'm' nor 'w' is the widest lowercase letter");

        // The space advances without drawing ink.
        let (space_advance, space_spec) = stroke::glyph(' ').unwrap();
        assert!(space_advance > 0.0 && space_spec.trim().is_empty());
    }

    /// A TEXT that starts with neutral characters before a Hebrew word ("- פרוייקט") keeps them
    /// on the left, as `AutoCAD` draws it; the line's own direction (first strong character) would
    /// put the dash on the right (#2500).
    #[test]
    fn text_runs_left_to_right_whatever_its_first_strong_character() {
        let s = "- \u{05E4}\u{05E8}\u{05D5}\u{05D9}\u{05E7}\u{05D8}";
        let dash = shape_stroke("-", 1.0, 1.0, 0.0).strokes;
        assert!(!dash.is_empty());
        let has_dash_first = |strokes: &[Vec<Vec2>]| dash.iter().all(|d| strokes.iter().any(|st| st == d));
        let (text, _) = place(&TextFont::Stroke, s, &TextParams::new(Vec2::ZERO, 1.0));
        assert!(has_dash_first(&text.strokes), "the dash starts the TEXT");
        // The line on its own (MTEXT pieces) still takes its direction from its first strong
        // character: right to left here, the dash after the word.
        let line = shape_stroke(s, 1.0, 1.0, 0.0);
        assert!(!has_dash_first(&line.strokes), "the dash ends a right-to-left line");
        // A line asked to run right to left does so without right-to-left letters too.
        assert!(has_dash_first(&shape_stroke_dir("- abc", 1.0, 1.0, 0.0, None).strokes));
        assert!(!has_dash_first(&shape_stroke_dir("- abc", 1.0, 1.0, 0.0, Some(true)).strokes), "the dash after the word");
        // Fit TEXT is measured as it is placed, so it spans its two points exactly.
        let fit = TextParams { h: Align::Fit, align_pt: Some(Vec2::new(10.0, 0.0)), ..TextParams::new(Vec2::ZERO, 1.0) };
        let (text, _) = place(&TextFont::Stroke, s, &fit);
        assert!((text.width - 10.0).abs() < 1e-9, "{}", text.width);
    }

    #[test]
    fn two_point_middle_vertical_spans_points() {
        for h in [Align::Aligned, Align::Fit] {
            let p = TextParams { h, v: VAlign::Middle, align_pt: Some(Vec2::new(12.0, 5.0)), ..TextParams::new(Vec2::ZERO, 2.0) };
            let (shaped, _) = place(&TextFont::Stroke, "SYNTHETIC", &p);
            assert!((shaped.width - p.insert.dist(p.align_pt.unwrap())).abs() < 1e-9);
        }
    }

    #[test]
    fn every_ascii_printable_has_a_glyph() {
        for c in ' '..='~' {
            assert!(stroke::glyph(c).is_some(), "missing glyph {c:?}");
        }
    }

    #[test]
    fn every_latin_1_printable_has_a_glyph() {
        // What AutoCAD's standard SHX fonts cover (the Western code page), the stroke font draws
        // itself, so such text keeps one font instead of taking a fallback font's for a character
        // (#3752). The soft hyphen is a format control, not a printable.
        for c in ('\u{00A1}'..='\u{00FF}').filter(|c| *c != '\u{00AD}') {
            let Some((w, spec)) = stroke::glyph(c) else { panic!("missing glyph {c:?}") };
            for st in stroke::strokes(spec) {
                for (x, y) in st {
                    assert!(x >= 0.0 && x <= w, "{c:?} x={x} w={w}");
                    assert!((-2.0..=9.0).contains(&y), "{c:?} y={y}");
                }
            }
        }
    }

    #[test]
    fn german_text_stays_in_the_stroke_font() {
        if ttf::fallback_glyph('ß').is_none() {
            return; // No installed font has ß: none could be drawn from a fallback.
        }
        let shaped = shape_stroke("Straße", 1.0, 1.0, 0.0);
        assert!(shaped.text.is_empty(), "a letter of Straße drawn from a fallback font");
    }

    /// A combining mark the stroke font lacks, from a fallback font that gives it a width of its
    /// own with its ink right of its origin (a font that leaves marks to a shaper), is centred on
    /// the letter before it and adds no width, measured or drawn (#5377).
    #[test]
    fn a_fallback_mark_sits_on_its_stroke_letter() {
        let mark = ttf::synthetic_face(&[('\u{301}', 1000)]);
        let (marked, measured) =
            ttf::with_fallback_face("cadcraft-spacing-mark", &mark, || (shape_stroke("l\u{301}", 1.0, 1.0, 0.0), line_width("l\u{301}", 1.0, 1.0)));
        let letter = shape_stroke("l", 1.0, 1.0, 0.0);
        let accent = Bounds2::from_points(marked.glyphs.iter().flatten().flatten().copied());
        assert!(!accent.is_empty(), "the mark is drawn from the fallback font");
        let mid = (accent.min.x + accent.max.x) / 2.0;
        assert!(mid > 0.0 && mid < letter.width, "the mark ({accent:?}) is over the letter (0 to {})", letter.width);
        assert!((marked.width - letter.width).abs() < 1e-9, "the mark adds no width");
        assert!((measured - marked.width).abs() < 1e-9);
    }

    /// COMBINING HORN, which attaches to the right of its letter, keeps that side when the stroke
    /// font draws it from a fallback font, whether or not that font gives it a width: it is drawn
    /// in the right of the letter, within its span, so it doesn't run into the letter after it.
    /// It adds no width (#5377).
    #[test]
    fn a_fallback_horn_keeps_the_right_of_its_stroke_letter() {
        // U+031B has Canonical_Combining_Class 216, Attached_Above_Right (UCD DerivedCombiningClass.txt).
        // The test mark's ink is wider than the stroke font's o: on a wide letter, m, the side
        // it is drawn at shows.
        let letter = shape_stroke("m", 1.0, 1.0, 0.0).width;
        let plain = shape_stroke("mn", 1.0, 1.0, 0.0).width;
        // Where the n's pen is: its ink starts there or after.
        let n = plain - shape_stroke("n", 1.0, 1.0, 0.0).width;
        for advance in [1000, 0] {
            // With no width, its font hangs its ink from the pen after its letter, left of its origin.
            let mark = ttf::synthetic_face_at(&[('\u{31B}', advance)], if advance > 0 { 0 } else { -250 });
            let (marked, measured) = ttf::with_fallback_face("cadcraft-side-mark", &mark, || {
                (shape_stroke("m\u{31B}n", 1.0, 1.0, 0.0), line_width("m\u{31B}n", 1.0, 1.0))
            });
            let horn = Bounds2::from_points(marked.glyphs.iter().flatten().flatten().copied());
            assert!(!horn.is_empty(), "advance {advance}: the mark is drawn from the fallback font");
            assert!(horn.min.x > -1e-9 && horn.max.x < letter + 1e-9, "advance {advance}: the horn ({horn:?}) leaves the letter (0 to {letter})");
            assert!(horn.max.x < n + 1e-9, "advance {advance}: the horn ({horn:?}) runs into the n at {n}");
            assert!(horn.min.x > letter - horn.max.x, "advance {advance}: the horn ({horn:?}) isn't at the right of the letter (0 to {letter})");
            assert!((marked.width - plain).abs() < 1e-9, "advance {advance}: the mark adds no width");
            assert!((measured - marked.width).abs() < 1e-9);
        }
    }

    /// Fallback marks with no letter before them have nothing to be drawn on: each keeps its
    /// width, as in TrueType and SHX text, measured or drawn.
    #[test]
    fn fallback_marks_without_a_stroke_letter_keep_their_widths() {
        let mark = ttf::synthetic_face(&[('\u{301}', 1000)]);
        let (one, two, measured) = ttf::with_fallback_face("cadcraft-spacing-mark", &mark, || {
            (shape_stroke("\u{301}", 1.0, 1.0, 0.0), shape_stroke("\u{301}\u{301}", 1.0, 1.0, 0.0), line_width("\u{301}\u{301}", 1.0, 1.0))
        });
        assert!(one.width > 0.0, "the mark is drawn with a width");
        assert!((two.width - 2.0 * one.width).abs() < 1e-9, "width {} for two marks of {}", two.width, one.width);
        assert!((measured - two.width).abs() < 1e-9);
    }

    /// An underline or overline toggled on or off at a combining mark drawn on its letter stays
    /// inside the line, which the mark adds no width to (#5377).
    #[test]
    fn a_rule_at_a_fallback_mark_stays_in_the_line() {
        let mark = ttf::synthetic_face(&[('\u{301}', 1000)]);
        for s in ["l%%u\u{301}", "l%%o\u{301}", "%%ul%%u\u{301}", "%%ol%%o\u{301}"] {
            let shaped = ttf::with_fallback_face("cadcraft-spacing-mark", &mark, || shape_stroke(s, 1.0, 1.0, 0.0));
            let rules = shaped.strokes.iter().flatten().filter(|p| (p.y + 0.2).abs() < 1e-9 || (p.y - 1.2).abs() < 1e-9);
            for p in rules {
                assert!(p.x > -1e-9 && p.x < shaped.width + 1e-9, "{s:?}: a rule reaches {} outside 0 to {}", p.x, shaped.width);
            }
        }
    }

    #[test]
    fn glyph_points_stay_in_grid() {
        for c in ' '..='~' {
            let (w, spec) = stroke::glyph(c).unwrap();
            for st in stroke::strokes(spec) {
                for (x, y) in st {
                    assert!(x >= 0.0 && x <= w, "{c:?} x={x} w={w}");
                    // Hershey's tall symbols (parens, brackets, '#', '/') overshoot
                    // the cap height by 4 of its 21 units.
                    assert!((-2.0..=25.0 * stroke::CAP / 21.0).contains(&y), "{c:?} y={y}");
                }
            }
        }
    }

    #[test]
    fn control_codes() {
        let d: String = decode_controls("45%%d %%p0.1 %%c10 100%%%").iter().map(|x| x.0).collect();
        assert_eq!(d, "45° ±0.1 ⌀10 100%");
        let u = decode_controls("%%uab%%uc");
        assert!(u[0].1 && u[1].1 && !u[2].1);
        assert_eq!(decode_controls("%%065")[0].0, 'A');
        assert_eq!(decode_controls("%%").len(), 2);
    }

    /// #1608: the diameter sign a font lacks is shown as its empty set or Ø, in that order; no
    /// other character has substitutes.
    #[test]
    fn diameter_sign_substitutes_in_order() {
        assert_eq!(substitutes('⌀'), &['∅', 'Ø']);
        assert_eq!(substitutes('∅'), &['⌀', 'Ø']);
        for c in ['Ø', 'ø', 'A', '°', '\u{E000}'] {
            assert!(substitutes(c).is_empty(), "{c:?}");
        }
        let has = |c: char| c == 'Ø';
        assert_eq!(substitutes('⌀').iter().copied().find(|&s| has(s)), Some('Ø'));
        let has = |c: char| c == '∅' || c == 'Ø';
        assert_eq!(substitutes('⌀').iter().copied().find(|&s| has(s)), Some('∅'));
    }

    /// The stroke font draws U+2205 (what some files store `%%c` as) as its diameter sign, not
    /// as a missing-glyph box or a fallback font's glyph.
    #[test]
    fn empty_set_is_the_stroke_diameter_sign() {
        let a = shape_stroke("\u{2205}50", 1.0, 1.0, 0.0);
        assert_eq!(a, shape_stroke("\u{2300}50", 1.0, 1.0, 0.0));
        assert_eq!(a, shape_stroke("%%c50", 1.0, 1.0, 0.0));
        assert!(a.glyphs.is_empty(), "no fallback glyphs");
        assert!((line_width("\u{2205}50", 1.0, 1.0) - a.width).abs() < 1e-9);
    }

    #[test]
    fn line_metrics_scale_with_height() {
        let a = layout_line("HELLO", 1.0, 1.0, 0.0);
        let b = layout_line("HELLO", 2.0, 1.0, 0.0);
        assert!((b.width - 2.0 * a.width).abs() < 1e-9);
        assert!((line_width("HELLO", 1.0, 1.0) - a.width).abs() < 1e-9);
    }

    #[test]
    fn center_alignment_centres_on_point() {
        let (_, bb) = place_text("ABC", Vec2::ZERO, Some(Vec2::new(10.0, 0.0)), 1.0, 0.0, 1.0, 0.0, Align::Center, VAlign::Baseline);
        assert!((bb.center().x - 10.0).abs() < 1e-9);
    }

    #[test]
    fn rtl_text_justification_works_on_the_text_box() {
        // Right- and centre-justified right-to-left TEXT: the box sits on the alignment point
        // and every glyph stays inside it.
        for (h, want) in [(Align::Right, 10.0), (Align::Center, 10.0 - 0.5), (Align::Left, 0.0)] {
            let p = TextParams { h, align_pt: Some(Vec2::new(10.0, 0.0)), ..TextParams::new(Vec2::ZERO, 1.0) };
            let (sh, bb) = place(&TextFont::Stroke, "قیمت 25 تومان", &p);
            let edge = match h {
                Align::Right => bb.max.x,
                Align::Center => bb.center().x - 0.5,
                _ => bb.min.x,
            };
            assert!((edge - want).abs() < 1e-9, "{h:?}: {edge}");
            // An installed Arabic-script font may overhang its advance a little (ink outside
            // the box is normal); a tenth of the height keeps this independent of the machine.
            for q in sh.outlines().iter().flatten() {
                assert!(q.x >= bb.min.x - 0.1 && q.x <= bb.max.x + 0.1, "{h:?}: {} outside {:?}", q.x, bb);
            }
        }
    }

    #[test]
    fn fit_spans_both_points() {
        let (_, bb) = place_text("ABC", Vec2::ZERO, Some(Vec2::new(10.0, 0.0)), 1.0, 0.0, 1.0, 0.0, Align::Fit, VAlign::Baseline);
        assert!((bb.width() - 10.0).abs() < 1e-6);
        assert!((bb.max.y - 1.0).abs() < 1e-9);
    }
}

#[cfg(test)]
mod ttf_tests {
    #[test]
    fn system_font_outlines_when_available() {
        // Skips cleanly when no common system font is installed.
        let Some(face) = ["Arial", "Helvetica", "DejaVuSans", "Verdana", "LiberationSans-Regular"].iter().find_map(|n| crate::ttf::find(n)) else {
            return;
        };
        let run = crate::ttf::layout_line(&face, "CAD", 1.0, 1.0, 0.0).unwrap();
        assert!(run.strokes.len() >= 3, "glyph contours");
        assert!(run.width > 1.5 && run.width < 4.0, "width {}", run.width);
        let maxy = run.strokes.iter().flatten().map(|p| p.y).fold(f64::MIN, f64::max);
        assert!((maxy - 1.0).abs() < 0.1, "cap height ~ text height, got {maxy}");
    }

    /// #1608: `%%c` in a text style whose TrueType font has neither U+2300 nor U+2205 (Arial,
    /// Liberation Sans, Times...) is that font's Ø, not its missing-glyph box; so is U+2205,
    /// which some files store the symbol as. Skips cleanly when no such font is installed.
    #[test]
    fn diameter_sign_in_a_font_without_it_is_its_o_slash() {
        let fonts = ["LiberationSans-Regular", "Arial", "Helvetica", "Verdana", "Times New Roman", "LiberationSerif-Regular"];
        let Some(face) =
            fonts.iter().filter_map(|n| crate::ttf::find(n)).find(|f| !f.has_glyph('\u{2300}') && !f.has_glyph('\u{2205}') && f.has_glyph('Ø'))
        else {
            return;
        };
        let o_slash = crate::ttf::shape(&face, "Ø50", 1.0, 1.0, 0.0).unwrap();
        for s in ["%%c50", "\u{2300}50", "\u{2205}50"] {
            let sh = crate::ttf::shape(&face, s, 1.0, 1.0, 0.0).unwrap();
            assert_eq!(sh.glyphs, o_slash.glyphs, "{s}");
            assert_eq!(sh.text.first().map(|t| (t.gid, t.ch)), o_slash.text.first().map(|t| (t.gid, t.ch)), "{s}: the PDF glyph");
            assert!((crate::ttf::width(&face, s, 1.0, 1.0).unwrap() - o_slash.width).abs() < 1e-9, "{s}");
        }
        // The same on a line with right-to-left text (the shaped path): the face's Ø, not the
        // stroke font's last resort, at the same width. The line keeps the order its own text
        // gives it: "⌀50 א" reads right to left (⌀ is bidi-neutral, Ø left-to-right), so the Ø
        // is its rightmost glyph, where a font with ⌀ puts the sign; "Ø50 א" reads left to right.
        let rtl = crate::complex::shape(Some(&face), "\u{2300}50 \u{5D0}", 1.0, 1.0, 0.0, None).unwrap();
        let o_rtl = crate::complex::shape(Some(&face), "Ø50 \u{5D0}", 1.0, 1.0, 0.0, None).unwrap();
        let x0 = |g: &[Vec<cadcraft_geom::Vec2>]| g.iter().flatten().map(|p| p.x).fold(f64::MAX, f64::min);
        let same_shape = |a: &[Vec<cadcraft_geom::Vec2>], b: &[Vec<cadcraft_geom::Vec2>]| {
            let (ax, bx) = (x0(a), x0(b));
            a.len() == b.len()
                && a.iter().zip(b).all(|(c, d)| {
                    c.len() == d.len() && c.iter().zip(d).all(|(p, q)| (p.x - ax - (q.x - bx)).abs() < 1e-9 && (p.y - q.y).abs() < 1e-9)
                })
        };
        // Empty glyphs (the space) keep a slot for text export but have no position to compare.
        let rightmost = rtl.glyphs.iter().filter(|g| !g.is_empty()).max_by(|a, b| x0(a).total_cmp(&x0(b))).unwrap();
        assert!(same_shape(rightmost, o_slash.glyphs.first().unwrap()), "the face's Ø at the right end");
        assert!(same_shape(o_rtl.glyphs.first().unwrap(), o_slash.glyphs.first().unwrap()), "Ø at the left end of a left-to-right line");
        assert_eq!(rtl.glyphs.len(), o_rtl.glyphs.len());
        assert!((rtl.width - o_rtl.width).abs() < 1e-9);
        assert!(rtl.strokes.is_empty(), "no stroke-font glyphs");
    }

    #[test]
    fn stroke_names_are_not_ttf() {
        assert!(crate::ttf::find("txt.shx").is_none());
        assert!(crate::ttf::find("").is_none());
        let junk = crate::ttf::Face { bytes: std::sync::Arc::new(b"not a font".to_vec()), index: 0 };
        assert!(crate::ttf::layout_line(&junk, "x", 1.0, 1.0, 0.0).is_none());
    }

    #[test]
    fn fallback_ranking_prefers_wide_coverage_regular_fonts() {
        let stems: Vec<String> =
            ["zapfino", "dejavusans", "notosanscjk-bold", "notosanscjk-regular", "wqy-zenhei", "notosansarabic-regular", "arial", "unifont"]
                .map(String::from)
                .to_vec();
        let r = crate::ttf::rank_fallback(&stems);
        assert_eq!(r.first().map(String::as_str), Some("notosanscjk-regular"));
        assert_eq!(r.get(1).map(String::as_str), Some("notosanscjk-bold"));
        assert_eq!(r.get(2).map(String::as_str), Some("wqy-zenhei"));
        assert_eq!(r.get(r.len().wrapping_sub(2)).map(String::as_str), Some("unifont"), "a last resort, but ahead of unknown fonts");
        assert_eq!(r.last().map(String::as_str), Some("zapfino"));
        assert_eq!(r.len(), stems.len());
    }

    #[test]
    fn missing_glyph_without_fallback_draws_a_box() {
        // Private-use code points never take a fallback font: the stroke font's box, no panic.
        let sh = crate::shape_stroke("A\u{E000}", 1.0, 1.0, 0.0);
        let sh2 = crate::shape_stroke("A\u{E000}B", 1.0, 1.0, 0.0);
        assert!(sh.glyphs.is_empty() && sh2.glyphs.is_empty());
        let boxed = sh.strokes.iter().any(|s| crate::is_missing_glyph_box(s) && s.iter().any(|p| (p.y - 1.0).abs() < 1e-9));
        assert!(boxed, "missing-glyph box");
        assert!((crate::line_width("A\u{E000}B", 1.0, 1.0) - sh2.width).abs() < 1e-9);
    }

    #[test]
    fn hostile_collections_never_panic() {
        // A TTC header claiming many faces with bogus or truncated offsets.
        let mut ttc = b"ttcf\x00\x01\x00\x00\x7f\xff\xff\xff".to_vec();
        ttc.extend_from_slice(&[0xff; 16]);
        for bytes in [ttc.clone(), ttc[..10].to_vec(), b"ttcf".to_vec(), Vec::new()] {
            let arc = std::sync::Arc::new(bytes);
            assert!(crate::ttf::faces(&arc).is_empty());
            assert!(crate::ttf::Face::new(arc.clone(), 3).is_none());
            assert!(!crate::ttf::Face { bytes: arc, index: u32::MAX }.has_glyph('a'));
        }
        crate::ttf::register("cadcraft-hostile-test.ttc", ttc);
        assert!(crate::ttf::find("cadcraft-hostile-test.ttc").is_none());
        let _ = crate::ttf::fallback_for('\u{4E2D}');
    }

    #[test]
    fn font_alt_that_is_not_installed_keeps_the_stroke_font() {
        let _prefs = crate::ttf::PREFS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::ttf::set_fallback_fonts(" no-such-font-130 ; . ,other-missing ");
        assert_eq!(crate::ttf::fallback_fonts(), "no-such-font-130, other-missing");
        crate::ttf::set_fallback_fonts("");
        crate::ttf::set_font_alt("no-such-font-130");
        assert_eq!(crate::ttf::font_alt(), "no-such-font-130");
        assert!(!crate::TextFont::resolve("romans.shx").is_outline());
        crate::ttf::set_font_alt(".");
        assert_eq!(crate::ttf::font_alt(), "");
    }

    #[test]
    fn cjk_falls_back_to_an_installed_font_when_available() {
        // Skips cleanly when no installed font covers CJK.
        if crate::ttf::fallback_for('\u{4E2D}').is_none() {
            return;
        }
        let sh = crate::shape_stroke("AB\u{4E2D}\u{6587}", 1.0, 1.0, 0.0);
        assert_eq!(sh.glyphs.len(), 2, "two fallback glyphs");
        assert!(!sh.strokes.iter().any(|s| crate::is_missing_glyph_box(s)), "no missing-glyph boxes");
        assert!((crate::line_width("AB\u{4E2D}\u{6587}", 1.0, 1.0) - sh.width).abs() < 1e-9);
    }

    /// #674: CJK characters in stroke-font (SHX) text fill a square cell from the baseline to the
    /// text height, as a big font's do, instead of being sized by the fallback font's Latin cap
    /// height (which made them about 1.4 times too large and too widely spaced).
    #[test]
    fn cjk_in_stroke_text_fills_a_square_cell_like_a_big_font() {
        if crate::ttf::fallback_for('\u{4E2D}').is_none() {
            return;
        }
        let (h, wf) = (2.5, 0.8);
        let one = crate::shape_stroke("\u{4E2D}", h, wf, 0.0);
        let four = crate::shape_stroke("\u{4E2D}\u{6587}\u{5B57}\u{4F53}", h, wf, 0.0);
        let pts: Vec<_> = four.glyphs.iter().flatten().flatten().copied().collect();
        let (miny, maxy) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
        assert!(miny > -0.1 * h && maxy < 1.05 * h && maxy > 0.75 * h, "glyphs span {miny}..{maxy} for height {h}");
        let cell = h * wf;
        assert!(
            (one.width - cell).abs() < 0.05 * cell && (four.width - 4.0 * cell).abs() < 0.2 * cell,
            "widths {} and {}, cell {cell}",
            one.width,
            four.width
        );
        assert!((crate::line_width("\u{4E2D}\u{6587}\u{5B57}\u{4F53}", h, wf) - four.width).abs() < 1e-9);
        assert!(crate::is_wide('\u{3042}') && crate::is_wide('\u{AC00}') && crate::is_wide('\u{FF21}') && !crate::is_wide('A'));
    }
}

#[cfg(test)]
mod justify_tests {
    use super::*;

    const H: f64 = 2.5;

    /// `s` placed by the alignment point (0, 0) with justification `h`/`v` in `font`.
    fn placed(font: &TextFont, s: &str, h: Align, v: VAlign) -> (Shaped, Vec2) {
        let p = TextParams { align_pt: Some(Vec2::ZERO), h, v, ..TextParams::new(Vec2::ZERO, H) };
        (place(font, s, &p).0, baseline_start(font, s, &p))
    }

    /// The lowest and highest point of placed text's ink.
    fn ink_y(sh: &Shaped) -> (f64, f64) {
        let ys = sh.strokes.iter().flatten().chain(sh.glyphs.iter().flatten().flatten()).map(|q| q.y);
        ys.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), y| (lo.min(y), hi.max(y)))
    }

    /// A Middle (M) text is centred on its own ink, descenders included, as `AutoCAD` centres it,
    /// not at half the height: lowercase and descenders move the baseline (#2229).
    #[test]
    fn a_middle_text_is_centred_on_its_ink() {
        let font = TextFont::Stroke;
        let mut baselines = Vec::new();
        for s in ["ABC 123", "gjpqy", "Tg 1234 ABC", "ace"] {
            let (sh, start) = placed(&font, s, Align::Middle, VAlign::Baseline);
            let (lo, hi) = ink_y(&sh);
            assert!((f64::midpoint(lo, hi)).abs() < 1e-9, "{s}: ink {lo}..{hi} is centred on the alignment point");
            // The insertion point a DWG keeps (group 10) is the baseline start, below the ink's
            // middle by as much as the unplaced text's ink middle is above its baseline.
            let (lo0, hi0) = ink_y(&shape_line(&font, s, H, 1.0, 0.0));
            assert!((start.y + f64::midpoint(lo0, hi0)).abs() < 1e-9, "{s}: baseline start {start:?}");
            baselines.push((s, start.y));
        }
        // Capitals and digits span the height, so they stay at half of it.
        assert!((baselines[0].1 + H / 2.0).abs() < 1e-9, "{baselines:?}");
        // Descenders, or lowercase alone, bring the ink's middle down, so the baseline sits higher.
        for (s, y) in &baselines[1..] {
            if *s != "Tg 1234 ABC" {
                assert!(*y > -H / 2.0 + 0.1, "{s}: {baselines:?}");
            }
        }
    }

    /// Text that draws nothing has no ink to centre: it keeps half the height.
    #[test]
    fn a_middle_text_without_ink_keeps_half_the_height() {
        let (_, start) = placed(&TextFont::Stroke, " ", Align::Middle, VAlign::Baseline);
        assert!((start.y + H / 2.0).abs() < 1e-9, "{start:?}");
    }

    /// With the stroke font (as with `AutoCAD`'s SHX fonts), a bottom-justified text's baseline is
    /// a third of the height above its alignment point, and Middle Center still uses half.
    #[test]
    fn stroke_font_bottom_and_middle_center_are_unchanged() {
        let font = TextFont::Stroke;
        for h in [Align::Left, Align::Center, Align::Right] {
            let (_, start) = placed(&font, "gjpqy", h, VAlign::Bottom);
            assert!((start.y - H / 3.0).abs() < 1e-9, "{h:?}: {start:?}");
        }
        let (_, start) = placed(&font, "gjpqy", Align::Center, VAlign::Middle);
        assert!((start.y + H / 2.0).abs() < 1e-9, "MC: {start:?}");
    }

    /// With a TrueType font, a bottom-justified text's alignment point is at the face's descent,
    /// where its descenders end, as `AutoCAD` places it (#2229: Arial's is 0.296 of the height).
    /// Uses the first of these common fonts that is installed (Windows, macOS and Linux each have
    /// one); skips without any.
    #[test]
    fn a_bottom_justified_truetype_text_sits_on_its_descent() {
        let found = ["Arial", "Helvetica", "DejaVuSans", "Verdana", "LiberationSans-Regular"].into_iter().find_map(|n| ttf::find(n).map(|f| (n, f)));
        let Some((name, face)) = found else { return };
        let ratio = ttf::descent_ratio(&face).unwrap();
        let font = TextFont::Outline(face);
        let (sh, start) = placed(&font, "gjpqy", Align::Left, VAlign::Bottom);
        assert!((start.y - ratio * H).abs() < 1e-9, "{name}: {start:?}");
        // Only the real Arial file: with Liberation Sans installed and Arial not, "Arial" resolves to it (#1669).
        if name == "Arial" && ttf::installed_font_path("Arial").is_some() {
            assert!((ratio - 0.296).abs() < 0.01, "Arial's descent over cap height: {ratio}");
            // The descenders reach the alignment point's line: h/3 left them 0.1 above it.
            let (lo, _) = ink_y(&sh);
            assert!(lo.abs() < 0.02 * H, "descender bottom {lo} from the alignment point");
        }
        // And Middle centres the ink, as with the stroke font.
        let (sh, _) = placed(&font, "Tg 1234 ABC", Align::Middle, VAlign::Baseline);
        let (lo, hi) = ink_y(&sh);
        assert!((f64::midpoint(lo, hi)).abs() < 1e-9, "{name}: {lo}..{hi}");
    }

    /// Text that a transform leans past the shapers' limit keeps all of its lean when placed with
    /// [`place_leaning`]: each stroke point lands where the lean puts it, turned by the rotation. Placed
    /// with [`place`] the lean stops at the limit, and text within it is placed alike by both.
    #[test]
    fn leaning_text_keeps_the_lean_beyond_the_shear_limit() {
        let (at, height, rotation, shear) = (Vec2::new(0.4, 0.1), 0.5, 0.7, 49.995_f64);
        let params = |oblique: f64| TextParams { rotation, oblique, ..TextParams::new(at, height) };
        let scale = height / stroke::CAP;
        let spec = stroke::glyph('L').unwrap().1;
        let expected = |shear: f64| -> Vec<Vec2> {
            stroke::strokes(spec)
                .iter()
                .flatten()
                .map(|&(gx, gy)| at + Vec2::new(gx * scale + gy * scale * shear, gy * scale).rotate(rotation))
                .collect()
        };
        let points = |sh: &Shaped| -> Vec<Vec2> { sh.strokes.iter().flatten().copied().collect() };
        let same = |got: &[Vec2], want: &[Vec2]| got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.dist(*w) < 1e-9);
        let (leaning, _) = place_leaning(&TextFont::Stroke, "L", &params(shear.atan()));
        assert!(same(&points(&leaning), &expected(shear)), "{:?} against {:?}", points(&leaning), expected(shear));
        // The negative lean, too.
        let (leaning, _) = place_leaning(&TextFont::Stroke, "L", &params((-shear).atan()));
        assert!(same(&points(&leaning), &expected(-shear)), "{:?} against {:?}", points(&leaning), expected(-shear));
        let (clamped, _) = place(&TextFont::Stroke, "L", &params(shear.atan()));
        assert!(same(&points(&clamped), &expected(SHEAR_LIMIT)) && !same(&points(&clamped), &expected(shear)));
        for oblique in [0.0, 0.3, -0.3, 9.0_f64.atan()] {
            let (a, abb) = place(&TextFont::Stroke, "L", &params(oblique));
            let (b, bbb) = place_leaning(&TextFont::Stroke, "L", &params(oblique));
            assert!(a == b && abb == bbb, "oblique {oblique}");
        }
    }
}
