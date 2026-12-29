//! Dimension geometry generation from definition points and a dimension style: extension
//! lines (DIMEXO/DIMEXE, DIMSE1/2), arrowheads (DIMBLK/DIMBLK1/DIMBLK2, drawn in code) or ticks
//! (DIMTSZ, DIMDLE), fit (DIMATFIT, DIMTIX, DIMSOXD, DIMTOFL), suppressed halves (DIMSD1/2),
//! fixed-length extension lines (DIMFXL/DIMFXLON), text placement (DIMTAD, DIMTVP, DIMJUST,
//! DIMTIH/DIMTOH, DIMGAP, DIMTMOVE) and text formatting (DIMLUNIT, DIMDEC, DIMZIN, DIMRND,
//! DIMPOST, DIMTOL/DIMLIM with DIMTZIN and DIMTOLJ, DIMALT with DIMALTU/DIMALTZ/DIMALTRND,
//! DIMAZIN, DIMARCSYM) with its background (DIMTFILL). DIMPOST wraps angles as well, as
//! AutoCAD does (#1653).

use cadcraft_doc::{DimKind, DimStyle, Dimension};
use cadcraft_fonts::{MTextParams, TextFont};
use cadcraft_geom::Vec2;
use craft_dxf::mtext_tokens::{StackMode, Token, Tokens};

use crate::units::{NumFormat, format_decimal, format_linear};

mod arrowheads;
mod text;

use arrowheads::tick;
pub use arrowheads::{ArrowGeom, Arrowhead, arrow, arrowhead};
pub use text::{DimText, format_linear_value};

/// Most DIMBREAK gaps drawn per dimension.
const MAX_BREAKS: usize = 1000;

/// What a dimension line primitive is (for DIMCLRD / DIMCLRE colours).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineRole {
    /// Dimension line, arrowheads, ticks, leaders (DIMCLRD).
    Dim,
    /// Extension lines and centre marks (DIMCLRE).
    Ext,
}

#[derive(Clone, Debug, Default)]
pub struct DimGeometry {
    /// Every line (dimension and extension lines, open arrowheads, ticks).
    pub lines: Vec<Vec<Vec2>>,
    /// Role of each entry of `lines`.
    pub line_roles: Vec<LineRole>,
    /// Filled triangles (three points each) in the dimension line colour.
    pub fills: Vec<Vec<Vec2>>,
    /// DIMTFILL 1 or 2: the corners of the text's background, the text box widened by DIMGAP
    /// on every side (empty without a fill or text).
    pub text_fill: Vec<Vec2>,
    /// Indices into `lines` of the marks drawn with the text, over `text_fill`: the arc length
    /// symbol above the text (DIMARCSYM 1) and the DIMINSPECT frame.
    pub text_marks: Vec<usize>,
    /// Indices into `lines` of dimension lines that are curves sampled into points (an angular
    /// or arc length dimension's arc, the arc length symbol): runs of chords, not straight pieces.
    pub curves: Vec<usize>,
    /// Text strokes (stroke font, fraction bars, underlines).
    pub text: Vec<Vec<Vec2>>,
    /// Text glyph outlines (TrueType), grouped per glyph.
    pub text_glyphs: Vec<Vec<Vec<Vec2>>>,
    /// The font glyphs of `text_glyphs` (outline indices into it).
    pub text_runs: Vec<cadcraft_fonts::TextGlyph>,
    /// The colours typed in the text (`\C`, `\c`): the runs that together make up `text` and
    /// `text_glyphs`, in their order.
    pub text_colors: Vec<TextColorRun>,
    pub text_pos: Vec2,
    /// The measured value (DXF group 42): a length, or the angle in radians.
    pub measurement: f64,
    pub text_angle: f64,
    pub text_height: f64,
    /// Plain text of the dimension.
    pub value: String,
    /// The text as MTEXT contents (stacked fractions and tolerances).
    pub mtext: String,
    /// The part of the text after `\X`, drawn below the dimension line (DXF Reference: `\X`
    /// starts the text below it), as plain text, and where its centre is (#1055).
    pub below: Option<(String, Vec2)>,
    /// The part below the line as MTEXT contents, with its formatting codes, as it is drawn (empty
    /// without one).
    pub below_mtext: String,
    /// Indices into `lines` of the second extension line (DIMLTEX2); the other extension
    /// lines take DIMLTEX1.
    pub ext2_lines: Vec<usize>,
    /// DIMTMOVE 1's leader to text moved off the dimension line (its two ends), which is drawn as
    /// a dimension line but isn't the one the text measures.
    pub text_leader: Option<(Vec2, Vec2)>,
    /// A linear dimension's whole dimension line (its two feet), drawn or not: with DIMSD1 and
    /// DIMSD2 both on nothing of it is drawn, yet the text above and below `\X` still sits by it.
    pub dim_axis: Option<(Vec2, Vec2)>,
    /// DIMTMOVE 2 moved the text off the dimension line (#2513): `\X` leaves it at that distance
    /// rather than treating it as text centred on the line.
    text_moved_off_line: bool,
}

/// A run of a dimension's text in one colour.
#[derive(Clone, Debug, PartialEq)]
pub struct TextColorRun {
    /// The colour typed in the text; `None` is the dimension text's own (DIMCLRT).
    pub color: Option<cadcraft_fonts::MTextColor>,
    /// Its strokes, as indices into [`DimGeometry::text`].
    pub strokes: std::ops::Range<usize>,
    /// Its glyphs, as indices into [`DimGeometry::text_glyphs`].
    pub glyphs: std::ops::Range<usize>,
}

impl DimGeometry {
    /// Add laid out text, one colour run per piece.
    fn add_text(&mut self, pieces: Vec<cadcraft_fonts::MTextPiece>) {
        for p in pieces {
            let (strokes, glyphs) = (self.text.len(), self.text_glyphs.len());
            self.text_runs.extend(p.shaped.text.into_iter().map(|t| cadcraft_fonts::TextGlyph { outline: t.outline + glyphs, ..t }));
            self.text.extend(p.shaped.strokes);
            self.text_glyphs.extend(p.shaped.glyphs);
            self.text_colors.push(TextColorRun { color: p.color, strokes: strokes..self.text.len(), glyphs: glyphs..self.text_glyphs.len() });
        }
    }
    /// The geometry of one run of [`Self::text_colors`], ready to draw.
    pub(crate) fn shaped_run(&self, run: &TextColorRun) -> cadcraft_fonts::Shaped {
        let from = self.text_runs.partition_point(|t| t.outline < run.glyphs.start);
        let glyphs = self.text_runs.iter().skip(from).take_while(|t| t.outline < run.glyphs.end);
        cadcraft_fonts::Shaped {
            strokes: self.text.get(run.strokes.clone()).unwrap_or_default().to_vec(),
            glyphs: self.text_glyphs.get(run.glyphs.clone()).unwrap_or_default().to_vec(),
            width: 0.0,
            text: glyphs.map(|t| cadcraft_fonts::TextGlyph { outline: t.outline - run.glyphs.start, ..t.clone() }).collect(),
        }
    }
    /// The contents of the MTEXT that stands for the dimension's text in its `*D` block and its
    /// EXPLODE pieces: `mtext`, the formatted text the dimension itself is drawn from, so stacks,
    /// heights and the other codes look the same there. Built from the plain `value`, a reopened
    /// dimension (drawn from its block) showed `\S5^ ;` as `5/` at full height (#2854).
    ///
    /// A typed diameter sign is written `%%c`, not ⌀ (U+2300), which no SHX font has, so other
    /// programs plot nothing for it, while every font draws `%%c` (#1645). `%%` codes already in
    /// the text (`%%c`, `%%d`, `%%%`) are copied whole, so they aren't escaped again. A literal `%`
    /// is written `%%%` where the text after it would make it start a code once the braces and
    /// format codes around it are dropped, as they are when the contents are read back: before a
    /// typed sign, before a `%%` code, or before another such `%`.
    pub fn mtext_contents(&self) -> String {
        Self::mtext_code(&self.mtext)
    }
    /// The contents and centre of the MTEXT that stands for the part below the line in the `*D`
    /// block and the EXPLODE pieces, written from the formatted text it is drawn from, as
    /// [`Self::mtext_contents`] is for the text above. `None` when no text shows below the line.
    pub fn below_contents(&self) -> Option<(String, Vec2)> {
        let (_, at) = self.below.as_ref().filter(|(shown, _)| !shown.is_empty())?;
        Some((Self::mtext_code(&self.below_mtext), *at))
    }
    /// The contents of an MTEXT for formatted text (`mtext`, as [`Self::mtext_contents`] writes it):
    /// the diameter sign as `%%c`, and a `%` escaped wherever the text after it, with its braces
    /// and format codes dropped, would start a code.
    pub fn mtext_code(text: &str) -> String {
        let (items, trailing) = split_items(text);
        let units = units(&items);
        let (kept, starts) = kept_text(&items, &units);
        let mut out = String::with_capacity(text.len() + 2);
        for (unit, start) in units.iter().zip(starts) {
            match *unit {
                Unit::Code { from, to } => {
                    for item in &items[from..to] {
                        write_item(&mut out, item, false);
                    }
                }
                Unit::Char { item } => write_item(&mut out, &items[item], starts_code(&kept, start)),
            }
        }
        out.push_str(&trailing);
        out
    }
    /// The `%` and diameter signs of plain text that is already decoded, as `value` and `below`
    /// are, for the contents of an MTEXT. Its `%%` sequences are literal text, not codes: `%%c6`
    /// is written `%%%%c6`, which reads back as `%%c6`. The diameter sign is written `%%c`
    /// (#1645). Braces, backslashes and line breaks are left as they are.
    pub fn plain_mtext_code(text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 2);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '⌀' => out.push_str("%%c"),
                '%' if matches!(chars.peek(), Some('%' | '⌀')) => out.push_str("%%%"),
                c => out.push(c),
            }
        }
        out
    }
    /// A dimension line that is a curve sampled into points: drawn as the run, but not a
    /// straight piece of the dimension.
    fn curve(&mut self, l: Vec<Vec2>) {
        if l.len() >= 2 {
            self.curves.push(self.lines.len());
            self.dim(l);
        }
    }
    fn dim(&mut self, l: Vec<Vec2>) {
        if l.len() >= 2 {
            self.lines.push(l);
            self.line_roles.push(LineRole::Dim);
        }
    }
    /// A dimension line that marks the text (see `text_marks`).
    fn text_mark(&mut self, l: Vec<Vec2>) {
        if l.len() >= 2 {
            self.text_marks.push(self.lines.len());
            self.dim(l);
        }
    }
    /// A mark drawn with the text that is a curve sampled into points (the arc length symbol):
    /// drawn over the text, but not a straight piece of the dimension.
    fn curve_mark(&mut self, l: Vec<Vec2>) {
        if l.len() >= 2 {
            self.curves.push(self.lines.len());
            self.text_mark(l);
        }
    }
    fn ext(&mut self, l: Vec<Vec2>) {
        if l.len() >= 2 {
            self.lines.push(l);
            self.line_roles.push(LineRole::Ext);
        }
    }
    /// Leave out the parts of the lines (of `role`, or all) within `r` of `c`.
    fn cut(&mut self, c: Vec2, r: f64, role: Option<LineRole>) {
        self.cut_lines(c, r, |g, i| role.is_none_or(|x| g.line_roles.get(i) == Some(&x)));
    }
    /// Leave out of the dimension line what is under the text `rows` (centre, size) at angle
    /// `angle`, with `gap` round them. A line beside the rows, or between them, stays whole.
    fn cut_under_text(&mut self, rows: [(Vec2, (f64, f64)); 2], angle: f64, gap: f64) {
        let Some((a, b)) = self.dim_axis else { return };
        let (u, x) = ((b - a).normalized(), Vec2::from_angle(angle));
        // A hair inside the text box: a row that only touches the line isn't on it.
        let hit = rows.iter().filter(|(c, (w, h))| line_in_box(a, u, *c, x, 0.999 * w, 0.999 * h).is_some());
        let spans = hit.filter_map(|(c, (w, h))| line_in_box(a, u, *c, x, w + 2.0 * gap, h + 2.0 * gap));
        let Some((t0, t1)) = spans.reduce(|p, q| (p.0.min(q.0), p.1.max(q.1))) else { return };
        self.cut_axis(a, u, t0, t1);
    }
    fn cut_axis(&mut self, a: Vec2, u: Vec2, t0: f64, t1: f64) {
        // Arrowheads, ticks, the jog, the text's own marks and DIMTMOVE 1's leader aren't on the line.
        let near = 1e-3 * self.text_height;
        self.cut_lines(a + u * ((t0 + t1) / 2.0), (t1 - t0) / 2.0, |g, i| {
            g.line_roles.get(i) == Some(&LineRole::Dim)
                && !g.text_marks.contains(&i)
                && g.lines.get(i).is_some_and(|l| l.iter().all(|p| (*p - a).dot(u.perp()).abs() <= near))
        });
    }
    /// Leave out the parts within `r` of `c` of the lines `takes` says (by their index).
    fn cut_lines(&mut self, c: Vec2, r: f64, takes: impl Fn(&Self, usize) -> bool) {
        if !(r > 0.0 && r.is_finite() && c.is_finite()) {
            return;
        }
        let mut lines = Vec::with_capacity(self.lines.len());
        let mut roles = Vec::with_capacity(self.lines.len());
        let (mut ext2, mut marks, mut curves) = (Vec::new(), Vec::new(), Vec::new());
        for (i, (l, rl)) in self.lines.iter().zip(&self.line_roles).enumerate() {
            let pieces = if takes(self, i) { cut_polyline(l, c, r) } else { vec![l.clone()] };
            for p in pieces {
                if self.ext2_lines.contains(&i) {
                    ext2.push(lines.len());
                }
                if self.text_marks.contains(&i) {
                    marks.push(lines.len());
                }
                if self.curves.contains(&i) {
                    curves.push(lines.len());
                }
                lines.push(p);
                roles.push(*rl);
            }
        }
        (self.lines, self.line_roles, self.ext2_lines, self.text_marks, self.curves) = (lines, roles, ext2, marks, curves);
    }
    /// Extension line 1 or 2 (`second`).
    fn ext_n(&mut self, l: Option<Vec<Vec2>>, second: bool) {
        if let Some(l) = l.filter(|l| l.len() >= 2) {
            if second {
                self.ext2_lines.push(self.lines.len());
            }
            self.ext(l);
        }
    }
    fn fill(&mut self, tris: Vec<Vec2>) {
        for t in tris.chunks(3) {
            if t.len() == 3 {
                self.fills.push(t.to_vec());
            }
        }
    }
    /// The lines with a role.
    pub fn lines_of(&self, role: LineRole) -> impl Iterator<Item = &Vec<Vec2>> {
        self.lines.iter().zip(&self.line_roles).filter(move |(_, r)| **r == role).map(|(l, _)| l)
    }
    /// The lineweight and linetype line `i` is drawn with, for a piece saved as an object of its
    /// own: DIMLWD and DIMLTYPE for the dimension line, DIMLWE and DIMLTEX1 or DIMLTEX2 for an
    /// extension line. `own` is what ByBlock in one of them stands for on the piece. A linetype
    /// the drawing does not have draws solid, so the piece takes Continuous.
    pub fn line_pen(
        &self,
        d: &cadcraft_doc::Drawing,
        style: &DimStyle,
        i: usize,
        own: (cadcraft_doc::Lineweight, &str),
    ) -> (cadcraft_doc::Lineweight, String) {
        let (lw, lt) = match self.line_roles.get(i) {
            Some(LineRole::Ext) if self.ext2_lines.contains(&i) => (style.ext_lineweight, &style.ext_linetype2),
            Some(LineRole::Ext) => (style.ext_lineweight, &style.ext_linetype1),
            _ => (style.dim_lineweight, &style.dim_linetype),
        };
        let lw = match cadcraft_doc::Lineweight::from_dxf(lw) {
            cadcraft_doc::Lineweight::ByBlock => own.0,
            lw => lw,
        };
        let lt = match lt.trim() {
            n if n.is_empty() || n.eq_ignore_ascii_case("ByBlock") => own.1.to_string(),
            n if n.eq_ignore_ascii_case("ByLayer") => "ByLayer".to_string(),
            n => d.linetype(n).map_or_else(|| "Continuous".to_string(), |t| t.name.clone()),
        };
        (lw, lt)
    }
    fn add_arrow(&mut self, kind: Arrowhead, a: ArrowGeom) {
        for l in a.lines {
            if kind.has_curved_outline() {
                self.curve(l);
            } else {
                self.dim(l);
            }
        }
        self.fill(a.tris);
    }
}

/// The part of the line through `a` along `u` inside the box `w` by `h` centred on `c`, `w` along
/// `x`, as distances from `a`. `None` when the line misses the box.
fn line_in_box(a: Vec2, u: Vec2, c: Vec2, x: Vec2, w: f64, h: f64) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for (axis, half) in [(x, w / 2.0), (x.perp(), h / 2.0)] {
        let (p, v) = ((a - c).dot(axis), u.dot(axis));
        if v.abs() < 1e-9 {
            if p.abs() >= half {
                return None;
            }
            continue;
        }
        let (s, e) = ((-half - p) / v, (half - p) / v);
        (t0, t1) = (t0.max(s.min(e)), t1.min(s.max(e)));
    }
    (t0 < t1).then_some((t0, t1))
}

/// The pieces of a polyline outside the circle (`c`, `r`).
fn cut_polyline(l: &[Vec2], c: Vec2, r: f64) -> Vec<Vec<Vec2>> {
    let mut out: Vec<Vec<Vec2>> = Vec::new();
    let mut keep = |a: Vec2, b: Vec2| {
        if a.dist(b) <= 1e-12 {
            return;
        }
        match out.last_mut() {
            Some(last) if last.last() == Some(&a) => last.push(b),
            _ => out.push(vec![a, b]),
        }
    };
    for w in l.windows(2) {
        let (p, q) = (w[0], w[1]);
        let dv = q - p;
        let (qa, f) = (dv.dot(dv), p - c);
        let (qb, qc) = (2.0 * f.dot(dv), f.dot(f) - r * r);
        let disc = qb * qb - 4.0 * qa * qc;
        if qa < 1e-24 || disc.is_nan() || disc <= 0.0 {
            keep(p, q);
            continue;
        }
        let sq = disc.sqrt();
        let (t0, t1) = ((-qb - sq) / (2.0 * qa), (-qb + sq) / (2.0 * qa));
        if t1 <= 0.0 || t0 >= 1.0 {
            keep(p, q);
            continue;
        }
        if t0 > 0.0 {
            keep(p, p + dv * t0);
        }
        if t1 < 1.0 {
            keep(p + dv * t1, q);
        }
    }
    out
}

fn ext_line(origin: Vec2, foot: Vec2, st: &DimStyle, k: f64) -> Option<Vec<Vec2>> {
    let v = foot - origin;
    let len = v.len();
    if len < 1e-12 {
        return None;
    }
    let u = v / len;
    let mut start = origin + u * (st.ext_offset * k);
    // DIMFXLON: a fixed length from the dimension line toward the origin (never past the offset).
    let fixed = st.fixed_ext_length * k;
    if st.fixed_ext && fixed.is_finite() && fixed >= 0.0 && fixed < len - st.ext_offset * k {
        start = foot - u * fixed;
    }
    Some(vec![start, foot + u * (st.ext_extend * k)])
}

/// An angle reduced to the readable range (text never upside down).
fn readable(a: f64) -> f64 {
    let mut a = cadcraft_geom::norm_angle(a);
    if a > std::f64::consts::FRAC_PI_2 + 1e-9 && a <= 3.0 * std::f64::consts::FRAC_PI_2 + 1e-9 {
        a -= std::f64::consts::PI;
    }
    a
}

struct DimConfig<'a> {
    dimension: &'a Dimension,
    style: &'a DimStyle,
    font: &'a DimText,
    scale: f64,
    arrow_size: f64,
    text_height: f64,
    gap: f64,
    tick_size: f64,
    ticks: bool,
    first_arrow: Arrowhead,
    second_arrow: Arrowhead,
    width_factor: f64,
}

impl<'a> DimConfig<'a> {
    fn new(dimension: &'a Dimension, style: &'a DimStyle, dimscale: f64, font: &'a DimText) -> Self {
        let scale = style.effective_scale(dimscale);
        let arrow_size = style.arrow_size * scale;
        let text_height = if font.fixed_height > 0.0 { font.fixed_height } else { style.text_height * scale };
        let tick_size = style.tick_size * scale;
        let first_arrow = if style.arrow_block1.is_empty() { &style.arrow_block } else { &style.arrow_block1 };
        let second_arrow = if style.arrow_block2.is_empty() { &style.arrow_block } else { &style.arrow_block2 };
        Self {
            dimension,
            style,
            font,
            scale,
            arrow_size,
            text_height,
            gap: style.text_gap.abs() * scale,
            tick_size,
            ticks: tick_size > 0.0,
            first_arrow: Arrowhead::parse(first_arrow),
            second_arrow: Arrowhead::parse(second_arrow),
            width_factor: if font.width_factor > 0.0 && font.width_factor.is_finite() { font.width_factor } else { 1.0 },
        }
    }

    fn text_params(&self, at: Vec2, rotation: f64) -> MTextParams {
        MTextParams {
            attach: 5,
            rotation,
            font: self.font.font.clone(),
            width_factor: self.width_factor,
            oblique: self.font.oblique,
            ..MTextParams::new(at, self.text_height)
        }
    }

    /// Text with `\X`: as wide as its wider part, as high as the part above the line (the part
    /// below goes on the other side of it).
    fn measure(&self, text: &str) -> (f64, f64) {
        match split_below(text) {
            (above, Some(below)) => {
                let ((wa, ha), (wb, _)) = (self.measure_one(above), self.measure_one(below));
                (wa.max(wb), ha)
            }
            (above, None) => self.measure_one(above),
        }
    }

    fn measure_one(&self, text: &str) -> (f64, f64) {
        if text.is_empty() {
            return (0.0, 0.0);
        }
        let layout = cadcraft_fonts::layout_mtext_with(text, &self.text_params(Vec2::ZERO, 0.0));
        (layout.bounds.width(), layout.bounds.height())
    }

    fn end(&self, geometry: &mut DimGeometry, kind: Arrowhead, tip: Vec2, direction: Vec2) -> f64 {
        if self.ticks {
            geometry.dim(tick(tip, direction, self.tick_size));
            0.0
        } else {
            geometry.add_arrow(kind, arrowhead(kind, tip, direction, self.arrow_size));
            kind.inset(self.arrow_size)
        }
    }
}

/// Generate the geometry of a dimension with the stroke font.
pub fn dimension_geometry(d: &Dimension, st: &DimStyle, dimscale: f64) -> DimGeometry {
    dimension_geometry_with(d, st, dimscale, &DimText { width_factor: 1.0, ..Default::default() })
}

/// Generate the geometry of a model-space dimension. The dimension's own overrides are applied
/// to `st`.
pub fn dimension_geometry_with(d: &Dimension, st: &DimStyle, dimscale: f64, font: &DimText) -> DimGeometry {
    dimension_geometry_in(d, st, dimscale, font, false)
}

/// Generate the geometry of a dimension in paper space (`paper`) or model space, which decides
/// what a negative DIMLFAC does. The dimension's own overrides are applied to `st`.
pub fn dimension_geometry_in(d: &Dimension, st: &DimStyle, dimscale: f64, font: &DimText, paper: bool) -> DimGeometry {
    geometry_with_style(d, st.with_overrides(&d.overrides), dimscale, font, paper, true)
}

/// The caller has applied the dimension's overrides and resolved the drawing's text style.
pub(super) fn geometry_with_style(
    d: &Dimension,
    mut overridden: DimStyle,
    dimscale: f64,
    font: &DimText,
    paper: bool,
    fill_glyphs: bool,
) -> DimGeometry {
    overridden.linear_factor = overridden.linear_factor_in(paper);
    let config = DimConfig::new(d, &overridden, dimscale, font);
    let st = config.style;
    let th = config.text_height;
    let gap = config.gap;
    let mut g = DimGeometry { text_height: th, ..Default::default() };
    let params = |at: Vec2, rotation: f64| config.text_params(at, rotation);
    let measure = |text: &str| config.measure(text);
    let mut text_angle = 0.0;
    let mut text_mid = d.text_mid.xy();
    let mut placement = None;
    // Place an end marker: tick or arrowhead. Returns how far the dimension line stops short.
    match d.kind {
        DimKind::Linear { .. } | DimKind::Aligned => placement = Some(linear::draw_linear(&config, &mut g, &mut text_angle, &mut text_mid)),
        DimKind::Radius if d.marks.jogged.is_some() => variants::draw_jogged_radius(&config, &mut g, &mut text_angle, &mut text_mid),
        DimKind::Radius | DimKind::Diameter => variants::draw_radius_or_diameter(&config, &mut g, &mut text_angle, &mut text_mid),
        DimKind::Angular | DimKind::Angular3P => variants::draw_angular(&config, &mut g, &mut text_angle, &mut text_mid),
        DimKind::Ordinate { x_type } => variants::draw_ordinate(&config, &mut g, &mut text_angle, &mut text_mid, x_type),
        DimKind::ArcLength => variants::draw_arc_length(&config, &mut g, &mut text_angle, &mut text_mid),
    }
    // DIMTEDIT Angle: an explicit text rotation wins.
    if d.text_rotation != 0.0 && d.text_rotation.is_finite() {
        text_angle = d.text_rotation;
    }
    // DIMBREAK: gaps in the dimension and extension lines.
    for b in d.marks.breaks.iter().take(MAX_BREAKS) {
        g.cut(b.at.xy(), b.size / 2.0, None);
    }
    if let Some(placement) = placement
        && d.user_text_pos
        && !g.mtext.is_empty()
        && split_below(&g.mtext).1.is_none()
    {
        let layout = cadcraft_fonts::layout_mtext_with(&g.mtext, &params(Vec2::ZERO, 0.0));
        linear::clear_placed_text(&config, &mut g, &mut text_mid, text_angle, placement, &layout, fill_glyphs);
    }
    // DIMINSPECT: a frame round the text, with separators between label, value and rate.
    if let Some(ins) = &d.marks.inspect
        && ins.shape < 2
        && !g.mtext.is_empty()
    {
        let (w, h) = measure(&g.mtext);
        let (x, y) = (Vec2::from_angle(text_angle), Vec2::from_angle(text_angle).perp());
        let at = |px: f64, py: f64| text_mid + x * px + y * py;
        let (hw, hh) = (w / 2.0 + gap, h / 2.0 + gap);
        // Widths of the label, value and rate as laid out: the two spaces between parts measured
        // in "x  x", the value is what the rest leaves.
        let gap2 = (measure("x  x").0 - 2.0 * measure("x").0).max(0.0);
        let (wl, wr) = (measure(&ins.label).0, measure(&ins.rate).0);
        let seps = usize::from(!ins.label.is_empty()) + usize::from(!ins.rate.is_empty());
        let wv = (w - wl - wr - gap2 * seps as f64).max(0.0);
        let mut left = -w / 2.0;
        if !ins.label.is_empty() {
            left += wl;
            g.text_mark(vec![at(left + gap2 / 2.0, -hh), at(left + gap2 / 2.0, hh)]);
            left += gap2;
        }
        if !ins.rate.is_empty() {
            left += wv;
            g.text_mark(vec![at(left + gap2 / 2.0, -hh), at(left + gap2 / 2.0, hh)]);
        }
        g.text_mark(vec![at(-hw, hh), at(hw, hh)]);
        g.text_mark(vec![at(-hw, -hh), at(hw, -hh)]);
        for side in [-1.0, 1.0] {
            if ins.shape == 0 {
                let ends =
                    (0..=12).map(|i| f64::from(i) * std::f64::consts::PI / 12.0).map(|a| at(side * (hw + hh * a.sin()), hh * a.cos())).collect();
                g.curve_mark(ends);
            } else {
                g.text_mark(vec![at(side * hw, hh), at(side * (hw + hh), 0.0), at(side * hw, -hh)]);
            }
        }
    }
    // `\X`: the text before it goes above the dimension line, the text after it below.
    if let (above, Some(below)) = split_below(&g.mtext) {
        let (above, below) = (above.to_string(), below.to_string());
        let n = Vec2::from_angle(text_angle).perp();
        let ((wa, ha), (wb, hb)) = (config.measure_one(&above), config.measure_one(&below));
        // The dimension line under the text: a linear or aligned dimension's own line, since on a
        // short dimension a tick can be longer than the line (#2513 review). Other kinds: the line
        // through its longest piece (the line may be broken round centred text), not DIMTMOVE 1's
        // leader.
        let axis = g.dim_axis.filter(|(a, b)| a.dist(*b) > cadcraft_geom::EPS);
        let leader = g.text_leader;
        let on_leader = |a: Vec2, b: Vec2| {
            leader.is_some_and(|(l0, l1)| {
                let eps = 1e-9 * (1.0 + l0.dist(l1));
                let near = |q: Vec2| on_line(q, l0, l1).dist(q) <= eps;
                near(a) && near(b)
            })
        };
        // The marks drawn with the text (DIMINSPECT's frame, the arc length symbol) aren't it either.
        let longest = g
            .lines
            .iter()
            .zip(&g.line_roles)
            .enumerate()
            .filter(|(i, (_, r))| **r == LineRole::Dim && !g.text_marks.contains(i))
            .flat_map(|(_, (l, _))| l.windows(2))
            .filter_map(|w| match w {
                [a, b] if !on_leader(*a, *b) => Some((*a, *b)),
                _ => None,
            })
            .max_by(|x, y| x.0.dist(x.1).total_cmp(&y.0.dist(y.1)));
        // With both halves of a zero-length dimension suppressed (DIMSD1, DIMSD2) the line isn't
        // drawn but is still there.
        let foot = axis.or(longest).or(g.dim_axis);
        if let Some((a, b)) = foot {
            let f = on_line(text_mid, a, b);
            // DIMJUST 3 and 4 turn the text along an extension line, beside it: it doesn't sit
            // on the dimension line, so it stays where it is and the part below goes under it,
            // in its own frame.
            let across = (b - a).normalized().perp().dot(n).abs() < 0.5;
            let below_mid = if across && st.text_just >= 3 && !d.user_text_pos {
                text_mid - n * (ha / 2.0 + gap + hb / 2.0)
            } else if g.text_moved_off_line {
                // Text DIMTMOVE 2 moved off the line stays at its distance (#2513); the part below
                // goes to the other side of the dimension line, DIMGAP clear of it by its own
                // extent across the line, which for turned text is along its rows.
                let m = (b - a).normalized().perp();
                let side = if (text_mid - f).dot(m) < 0.0 { -1.0 } else { 1.0 };
                let x = Vec2::from_angle(text_angle);
                f - m * (side * (gap + (wb * x.dot(m).abs() + hb * n.dot(m).abs()) / 2.0))
            } else {
                let off = (text_mid - f).dot(n);
                // Text centred on the line moves above it; text already off it stays where it is.
                let side = if off < 0.0 { -1.0 } else { 1.0 };
                if off.abs() < ha / 2.0 + gap * 0.5 && !d.user_text_pos {
                    text_mid = f + n * (side * (gap + ha / 2.0));
                }
                // As far from the line as the text above is when it sits at its place (whatever
                // clearance placed it, #2004), on the other side; text moved away (DIMTEDIT,
                // DIMTMOVE) leaves the part below at the usual clearance under the line. A taller
                // or shorter part below moves by half the difference.
                let above_off = (text_mid - f).dot(n).abs();
                let clearance = if above_off <= gap + ha { above_off } else { gap + ha / 2.0 };
                f - n * (side * (clearance + (hb - ha) / 2.0))
            };
            // Horizontal text on a vertical or sloped line is on the line, which goes round it.
            g.cut_under_text([(text_mid, (wa, ha)), (below_mid, (wb, hb))], text_angle, gap);
            let l = cadcraft_fonts::layout_mtext_with(&below, &params(below_mid, text_angle));
            g.add_text(l.pieces);
            g.below = Some((decode_value(&cadcraft_fonts::plain_mtext(&below)), below_mid));
            g.below_mtext = below;
        }
        g.mtext = above;
    }
    // DIMTFILL: a background behind the text, the text box plus DIMGAP on every side.
    if st.text_fill != 0 && !g.mtext.is_empty() {
        let (w, h) = measure(&g.mtext);
        let (x, y) = (Vec2::from_angle(text_angle), Vec2::from_angle(text_angle).perp());
        let (hw, hh) = (w / 2.0 + gap, h / 2.0 + gap);
        g.text_fill = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].into_iter().map(|(px, py)| text_mid + x * px + y * py).collect();
    }
    // DIMGAP below 0: a frame around the text and the arc symbol over it, widened by |DIMGAP| on
    // every side. A DIMINSPECT frame takes its place.
    if st.text_gap < 0.0 && !g.mtext.is_empty() && d.marks.inspect.as_ref().is_none_or(|ins| ins.shape >= 2) {
        let (w, h) = measure(&g.mtext);
        let (x, y) = (Vec2::from_angle(text_angle), Vec2::from_angle(text_angle).perp());
        // DIMARCSYM 1: the arc symbol's half width and how far its top is above the text's middle.
        let arc_over =
            (matches!(d.kind, DimKind::ArcLength) && st.arc_symbol == 1).then(|| ((w / 2.0).max(th / 2.0), h / 2.0 + gap / 2.0 + th * 0.35));
        let (hw, top) = arc_over.map_or((w / 2.0, h / 2.0), |(half, peak)| ((w / 2.0).max(half), (h / 2.0).max(peak)));
        let (hw, top, bottom) = (hw + gap, top + gap, h / 2.0 + gap);
        let corners: Vec<Vec2> =
            [(-hw, -bottom), (hw, -bottom), (hw, top), (-hw, top)].into_iter().map(|(px, py)| text_mid + x * px + y * py).collect();
        for (a, b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            g.text_mark(vec![*a, *b]);
        }
    }
    g.value = decode_value(&cadcraft_fonts::plain_mtext(&g.mtext));
    if !g.mtext.is_empty() {
        let l = cadcraft_fonts::layout_mtext_with(&g.mtext, &params(text_mid, text_angle));
        g.add_text(l.pieces);
    }
    g.text_pos = text_mid;
    g.text_angle = text_angle;
    g
}

mod linear;
mod variants;

/// A linear or aligned dimension's raw measurement and plain label without
/// laying out glyphs, arrows or breaks. Pass its effective style, including
/// per-entity overrides and the linear factor for the space being measured.
pub fn linear_dimension_label(d: &Dimension, style: &DimStyle) -> Option<(f64, String)> {
    if !matches!(d.kind, DimKind::Linear { .. } | DimKind::Aligned) {
        return None;
    }
    let (_, length) = linear::measurement(d);
    let label = text::linear_text(length, d, style, "");
    Some((length, decode_value(&cadcraft_fonts::plain_mtext(&label.replace("\\X", "\n")))))
}

/// The foot of `p` on the line through `a` and `b`.
fn on_line(p: Vec2, a: Vec2, b: Vec2) -> Vec2 {
    let ab = b - a;
    let len2 = ab.dot(ab);
    if len2 <= 0.0 || !len2.is_finite() {
        return a;
    }
    a + ab * ((p - a).dot(ab) / len2)
}

/// Dimension text split at `\X` (text below the dimension line): the part above and, when there
/// is one, the part below.
fn split_below(text: &str) -> (&str, Option<&str>) {
    match text.split_once("\\X") {
        Some((above, below)) => (above, Some(below)),
        None => (text, None),
    }
}

/// One character of formatted contents that `plain_mtext` keeps, written as `raw`, with the markup
/// before it (the braces and format codes `plain_mtext` drops) written as it is.
struct Item {
    markup: String,
    ch: char,
    raw: String,
}

/// One unit of the kept text as `decode_controls` reads it: a `%%` code over the items `from..to`
/// (with its digits, for a character code), or the single item `item`.
enum Unit {
    Code { from: usize, to: usize },
    Char { item: usize },
}

/// Whether `c` after `%%` makes a code `decode_controls` reads: `d`, `p`, `c`, `%`, `u` or `o` in
/// any case, or a digit (a character code).
fn is_code_char(c: char) -> bool {
    matches!(c.to_ascii_lowercase(), 'd' | 'p' | 'c' | '%' | 'u' | 'o') || c.is_ascii_digit()
}

/// The four hex digits at the start of `s`, as a number.
fn hex4(s: &str) -> Option<u32> {
    let digits = s.get(..4)?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// The character of the `\U+XXXX` or `\M+nXXXX` escape at the start of `rest`, and its length in
/// bytes, as `craft_dxf::mtext::unescape_codes` reads it before the tokenizer does: a surrogate
/// pair is one character, a lone surrogate U+FFFD, and an `\M+` code page is `mif_escape_at`'s.
fn unicode_escape(rest: &str) -> Option<(char, usize)> {
    if let Some(unit) = rest.strip_prefix("\\U+").and_then(hex4) {
        if !(0xD800..0xDC00).contains(&unit) {
            return Some((char::from_u32(unit).unwrap_or('\u{fffd}'), 7));
        }
        let low = rest.get(7..).and_then(|s| s.strip_prefix("\\U+")).and_then(hex4).filter(|lo| (0xDC00..0xE000).contains(lo));
        return Some(match low {
            Some(lo) => (char::from_u32(0x10000 + ((unit - 0xD800) << 10) + (lo - 0xDC00)).unwrap_or('\u{fffd}'), 14),
            None => ('\u{fffd}', 7),
        });
    }
    let m = rest.strip_prefix("\\M+")?;
    if m.get(..1).is_some_and(|d| d.bytes().all(|b| b.is_ascii_digit())) && m.get(1..).and_then(hex4).is_some() {
        let chars: Vec<char> = rest.chars().take(8).collect();
        return Some((craft_dxf::mif_escape_at(&chars, 0).unwrap_or('\u{fffd}'), 8));
    }
    None
}

/// The items of formatted contents, and the markup after the last one. What each escape shows
/// and hides is the shared tokenizer's (`craft_dxf::mtext_tokens`, read as `plain_mtext` reads
/// it): a stack's argument is text, an argument code hides its argument to the `;`, the
/// underline and overline codes hide nothing, and a code the tokenizer does not know is shown as
/// a backslash followed by the text after it, which is read on as text.
fn split_items(text: &str) -> (Vec<Item>, String) {
    let mut items: Vec<Item> = Vec::new();
    let mut markup = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '{' || c == '}' {
            markup.push(c);
            rest = &rest[1..];
            continue;
        }
        if c == '\r' {
            // `plain_mtext` drops a carriage return.
            markup.push(c);
            rest = &rest[1..];
            continue;
        }
        if c != '\\' {
            items.push(Item { markup: std::mem::take(&mut markup), ch: c, raw: c.to_string() });
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if let Some((ch, len)) = unicode_escape(rest) {
            items.push(Item { markup: std::mem::take(&mut markup), ch, raw: rest[..len].to_string() });
            rest = &rest[len..];
            continue;
        }
        match Tokens::new(rest, StackMode::Plain).next() {
            // A trailing lone backslash is dropped by `plain_mtext`. The tokenizer returns no
            // other token for a backslash that is followed by text, so the rest is this case too.
            None | Some(Token::Char(_) | Token::OpenGroup | Token::CloseGroup) => {
                markup.push(c);
                rest = &rest[1..];
            }
            Some(Token::Stack(arg)) => {
                // The argument runs to the `;`, or to the end: `end` is past it, `stop` past the `;`.
                let end = "\\S".len() + arg.len();
                let stop = end + usize::from(rest[end..].starts_with(';'));
                // The stack shows its text with `^` and `#` as `/`, and `plain_mtext` drops the
                // slashes at its end: those are markup, as are the bytes of the code itself.
                let shown = arg.trim_end_matches(['^', '#', '/']).len();
                markup.push_str("\\S");
                // `plain_mtext` decodes `\U+` and `\M+` escapes before it tokenizes, so an escape in
                // the argument is a character of the stack, and its bytes are what is written.
                let body = &arg[..shown];
                let mut at = 0;
                while let Some(c) = body[at..].chars().next() {
                    let (raw_ch, len) = unicode_escape(&body[at..]).unwrap_or((c, c.len_utf8()));
                    let ch = if matches!(raw_ch, '^' | '#') { '/' } else { raw_ch };
                    items.push(Item { markup: std::mem::take(&mut markup), ch, raw: body[at..at + len].to_string() });
                    at += len;
                }
                markup.push_str(&arg[shown..]);
                markup.push_str(&rest[end..stop]);
                rest = &rest[stop..];
            }
            Some(Token::Argument(code, arg)) => {
                let end = 1 + code.len_utf8() + arg.len();
                let stop = end + usize::from(rest[end..].starts_with(';'));
                markup.push_str(&rest[..stop]);
                rest = &rest[stop..];
            }
            Some(Token::Control(code)) => {
                let (ch, shown) = match code {
                    'P' | 'N' => ('\n', true),
                    '~' => (' ', true),
                    '\\' | '{' | '}' => (code, true),
                    _ => (code, false),
                };
                if shown {
                    items.push(Item { markup: std::mem::take(&mut markup), ch, raw: rest[..2].to_string() });
                } else {
                    markup.push_str(&rest[..2]);
                }
                rest = &rest[2..];
            }
            // The code is shown as typed: the backslash is an item of its own, and the code is
            // read on from the next loop as text (a sign after it is still a sign).
            Some(Token::Unknown(_)) => {
                items.push(Item { markup: std::mem::take(&mut markup), ch: '\\', raw: "\\".to_string() });
                rest = &rest[1..];
            }
        }
    }
    (items, markup)
}

/// The units of the kept text, as `decode_controls` splits it: each `%%` code and each other
/// character. A `%` starts a code only when two `%`s and a code character follow it in the kept
/// text, so braces and format codes between them don't stop a code.
fn units(items: &[Item]) -> Vec<Unit> {
    let ch = |at: usize| items.get(at).map(|item| item.ch);
    let mut units = Vec::with_capacity(items.len());
    let mut i = 0;
    while i < items.len() {
        if ch(i) == Some('%') && ch(i + 1) == Some('%') && ch(i + 2).is_some_and(is_code_char) {
            // A character code takes up to three digits in all.
            let mut to = i + 3;
            if ch(i + 2).is_some_and(|c| c.is_ascii_digit()) {
                while to < i + 5 && ch(to).is_some_and(|c| c.is_ascii_digit()) {
                    to += 1;
                }
            }
            units.push(Unit::Code { from: i, to });
            i = to;
        } else {
            units.push(Unit::Char { item: i });
            i += 1;
        }
    }
    units
}

/// The kept text as `decode_controls` reads it once the markup is gone, and where each unit starts
/// in it.
fn kept_text(items: &[Item], units: &[Unit]) -> (Vec<char>, Vec<usize>) {
    let mut kept = Vec::with_capacity(items.len());
    let mut starts = Vec::with_capacity(units.len());
    for unit in units {
        starts.push(kept.len());
        match *unit {
            Unit::Code { from, to } => kept.extend(items[from..to].iter().map(|item| item.ch)),
            Unit::Char { item } => match items[item].ch {
                '⌀' => kept.extend(['%', '%', 'c']),
                c => kept.push(c),
            },
        }
    }
    (kept, starts)
}

/// Whether the `%` at `start` in the kept text starts a code: a second `%` and a code character
/// follow it.
fn starts_code(kept: &[char], start: usize) -> bool {
    kept.get(start + 1) == Some(&'%') && kept.get(start + 2).copied().is_some_and(is_code_char)
}

/// Writes `item` with its markup: a typed sign as `%%c`, a `%` as `%%%` when `escape` (it would
/// start a code), and anything else as it is.
fn write_item(out: &mut String, item: &Item, escape: bool) {
    out.push_str(&item.markup);
    match item.ch {
        '%' if escape => out.push_str("%%%"),
        '⌀' => out.push_str("%%c"),
        _ => out.push_str(&item.raw),
    }
}

/// `%%` codes in the plain value become their characters (`%%c` → ⌀, `%%p` → ±, `%%d` → °).
fn decode_value(s: &str) -> String {
    cadcraft_fonts::decode_controls(s).into_iter().map(|(c, _, _)| c).collect()
}

#[cfg(test)]
mod tests;
