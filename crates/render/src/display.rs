use super::{Bounds2, Handle, Pen, Rgb, Sheet, Vec2, outline};

/// Handle carried by model-space geometry drawn inside a paper-space viewport (it belongs to no
/// single paper-space entity, so selection highlighting never matches it).
pub const VIEWPORT_CONTENT: Handle = Handle(0);

/// [`DisplayList::prim_layers`] of a primitive whose layer isn't in the layer table.
pub const NO_LAYER: u32 = u32::MAX;

/// What a display-list primitive draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// `verts[start..start+len]` as a connected polyline.
    Polyline,
    /// `tris[start..start+len]`, three vertices per triangle.
    Tris,
    /// A wipeout: triangles laid out like [`Kind::Tris`], filled with the background colour
    /// (paper white when plotting, the canvas colour on screen) so they hide what was drawn
    /// before them.
    Mask,
    /// A single point marker at `verts[start]`.
    Point,
    /// An infinite line or ray: `verts[start]` = base, `verts[start+1]` = unit direction.
    Infinite { ray: bool },
    /// A raster image, [`DisplayList::images`]`[index]`; `verts[start..start+4]` are its corners
    /// (top left, top right, bottom right, bottom left of the pixel grid).
    Image { index: u32 },
}

/// A raster image placed in the world.
#[derive(Clone, Debug, PartialEq)]
pub struct DImage {
    pub raster: std::sync::Arc<cadcraft_doc::Raster>,
    /// Where the top-left corner of the top-left pixel is.
    pub origin: Vec2,
    /// One pixel to the right and one pixel down, in world units.
    pub right: Vec2,
    pub down: Vec2,
    /// Closed outlines the image is cut to (all of them: its own clip boundary, then the
    /// viewports it is seen through). Empty: the whole image.
    pub clips: Vec<Vec<Vec2>>,
    /// Fade towards the background, percent (0..=100).
    pub fade: u8,
    /// Its brightness and contrast, applied to the pixels where they are drawn.
    pub tone: Tone,
    /// The image object itself, also inside a block or a viewport, where [`DPrim::handle`] is
    /// another's or [`VIEWPORT_CONTENT`]: which one a preview of new settings applies to.
    pub object: Handle,
}

/// An image's brightness and contrast, each 0..=100; 50 leaves the pixels as the file has them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tone {
    pub brightness: u8,
    pub contrast: u8,
}

impl Default for Tone {
    fn default() -> Self {
        Tone { brightness: 50, contrast: 50 }
    }
}

impl Tone {
    /// What a value from 0 to 1 becomes, before it is held to that range: `slope` times it plus
    /// `offset`.
    fn line(self) -> (f64, f64) {
        let shift = (f64::from(self.brightness.min(100)) - 50.0) / 100.0;
        let slope = match self.contrast.min(100) {
            100 => f64::from(u16::MAX),
            c => (f64::from(c) / 100.0 * std::f64::consts::FRAC_PI_2).tan(),
        };
        (slope, (shift - 0.5) * slope + 0.5 + shift)
    }

    /// Whether it turns different values into the same darkest or lightest one. Then averaging
    /// pixels before it is applied is not the same as after.
    pub fn clips(self) -> bool {
        let (slope, offset) = self.line();
        // Within half a step of the 256 values it makes no difference.
        const NEAR: f64 = 0.5 / 255.0;
        offset < -NEAR || slope + offset > 1.0 + NEAR
    }

    /// The new value of each red, green or blue value; `None` when nothing changes.
    ///
    /// Contrast spreads the values from (or draws them to) the middle: 0 leaves one grey, 100
    /// only the darkest and lightest value. Brightness moves them all: 0 is black, 100 white.
    /// Half of it moves the value before the contrast is applied and half after, so a brighter
    /// image keeps more light pixels at a high contrast and is a lighter grey at contrast 0.
    pub fn table(self) -> Option<[u8; 256]> {
        if self == Tone::default() {
            return None;
        }
        let (slope, offset) = self.line();
        let mut out = [0u8; 256];
        for (v, o) in (0u8..=255).zip(out.iter_mut()) {
            let x = f64::from(v) / 255.0 * slope + offset;
            *o = (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        Some(out)
    }

    /// `rgba` (four bytes to the pixel) with this tone; the opacity bytes stay.
    pub fn apply(self, rgba: &mut [u8]) {
        let Some(table) = self.table() else { return };
        for px in rgba.as_chunks_mut::<4>().0 {
            for v in &mut px[..3] {
                *v = table[usize::from(*v)];
            }
        }
    }
}

impl DImage {
    /// The world position of pixel-grid point (`x`, `y`), `y` down from the top.
    pub fn at(&self, x: f64, y: f64) -> Vec2 {
        self.origin + self.right * x + self.down * y
    }
    /// The pixel-grid point at world position `q` (the inverse of [`DImage::at`]); `None` for an
    /// image squashed to a line or a point.
    pub fn pixel_of(&self, q: Vec2) -> Option<Vec2> {
        let det = self.right.x * self.down.y - self.right.y * self.down.x;
        if !(det.is_finite() && det.abs() > 0.0) {
            return None;
        }
        let d = q - self.origin;
        Some(Vec2::new((d.x * self.down.y - d.y * self.down.x) / det, (self.right.x * d.y - self.right.y * d.x) / det))
    }
    /// How opaque the image is drawn, 0..=1: the object's opacity `alpha` (0..=255) less the fade.
    pub fn opacity(&self, alpha: u8) -> f32 {
        f32::from(alpha) / 255.0 * (1.0 - f32::from(self.fade.min(100)) / 100.0)
    }
    /// The corners: top left, top right, bottom right, bottom left.
    pub fn corners(&self) -> [Vec2; 4] {
        let (w, h) = (f64::from(self.raster.width()), f64::from(self.raster.height()));
        [self.at(0.0, 0.0), self.at(w, 0.0), self.at(w, h), self.at(0.0, h)]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DPrim {
    pub handle: Handle,
    pub color: Rgb,
    /// Colour 7 (directly, by layer or by block): drawn white on a dark background and black on
    /// a light one, see [`DPrim::display_rgb`]. Other colours keep their RGB.
    pub aci7: bool,
    /// Lineweight in mm (0 = thinnest).
    pub lw: f32,
    /// Transparency in percent (0 = opaque, at most 90): the object's own, its layer's when
    /// ByLayer, the block reference's when ByBlock, with [`Options::transparency`]; on an
    /// [`Options::on_screen`] build, at least the locked-layer fade (LAYLOCKFADECTL). Otherwise 0.
    pub transparency: u8,
    pub kind: Kind,
    pub start: u32,
    pub len: u32,
}

#[derive(Clone, Debug, Default)]
pub struct DisplayList {
    pub prims: Vec<DPrim>,
    pub verts: Vec<Vec2>,
    pub tris: Vec<Vec2>,
    /// The raster images drawn by [`Kind::Image`] primitives.
    pub images: Vec<DImage>,
    /// Plots ([`build_plot`]): for each primitive, the index in [`Drawing::layers`] of the layer
    /// it is drawn on (block contents on layer 0: the block reference's; [`NO_LAYER`] when the
    /// layer isn't in the table), for PDF layers. Empty for other lists.
    pub prim_layers: Vec<u32>,
    /// Plots: outline-font glyphs that a plotter can write as text instead of drawing the
    /// filled outline primitive they stand for ([`PlotText::prim`]), in drawing order.
    pub texts: Vec<PlotText>,
    pub bounds: Bounds2,
    /// The paper sheet when the list was built for a layout (paper space); the UI draws the
    /// white sheet, its shadow and the printable-area outline from it.
    pub sheet: Option<Sheet>,
    /// Block contents expanded while building (see [`MAX_BLOCK_EXPANSION`]).
    pub expanded: usize,
    /// The block-expansion budget, the point budget ([`crate::MAX_DISPLAY_POINTS`]) or the
    /// primitive budget ([`crate::MAX_DISPLAY_PRIMS`]) was spent: block contents or objects past it
    /// are not in the list; or a dashed run was drawn continuous past a dash limit
    /// ([`DisplayList::undashed`]); or plot style ends, joins or fill patterns were left out past
    /// the point budget ([`pen::apply`]). The screen,
    /// plots and exports draw what is here; the control channel and the MCP render report this,
    /// so an output that leaves contents out is never silent (#1070).
    pub truncated: bool,
    /// Dashed runs drawn continuous because of a dash limit: one run repeating its pattern past
    /// [`crate::MAX_RUN_DASH_ELEMENTS`], or the build past [`crate::MAX_DASH_ELEMENTS`] (#1069). Runs drawn
    /// continuous by rule (shorter than one period, a pattern under two pixels or, on screen, past
    /// 50,000 periods) are not counted.
    pub undashed: usize,
    /// Plots: the list has stroke-font text drawn with the points [`crate::Options::thin_text`] needs.
    pub thinned: bool,
    /// Dash pattern elements a build for the screen of model space visited, of
    /// [`crate::MAX_DASH_ELEMENTS`]; 0 for other lists.
    pub dash_elements: usize,
    /// Plot style end, join and fill style per primitive (parallel to `prims`; missing entries
    /// are "use object"), turned into geometry by [`pen::apply`].
    pub pens: Vec<Pen>,
}

/// A glyph of plotted text: the font glyph and, in world coordinates, where it sits. It is
/// drawn by primitive [`PlotText::prim`] (a filled outline in the primitive's colour); output
/// with real text writes the glyph instead of that primitive.
#[derive(Clone, Debug, PartialEq)]
pub struct PlotText {
    /// The filled outline primitive (index in [`DisplayList::prims`]); [`PlotText::NONE`] when
    /// the glyph has none in the list (clipped by a viewport).
    pub prim: u32,
    /// Triangle vertices of the outline when it was drawn, and their bounding box (a clipped
    /// outline has others).
    pub verts: u32,
    pub bounds: Bounds2,
    /// The glyph; its origin and em axes are in world coordinates.
    pub glyph: cadcraft_fonts::TextGlyph,
    /// The characters it shows after `glyph.ch`: a font can join a letter and its marks into one
    /// glyph. At most [`PlotText::MAX_JOINED`]; empty for most glyphs. Boxed
    /// to keep this struct small enough for a full list in the web build's 32-bit memory.
    pub joined: Box<str>,
}

impl PlotText {
    pub const NONE: u32 = u32::MAX;
    /// [`PlotText::prim`] of a glyph cut by a viewport edge.
    pub const CLIPPED: u32 = u32::MAX - 1;
    /// Most characters kept in [`PlotText::joined`], well above any real cluster: a PDF character
    /// map entry holds at most 512 bytes of UTF-16.
    pub const MAX_JOINED: usize = 100;
}

impl DPrim {
    /// The colour to draw with on `background`.
    pub fn display_rgb(&self, background: Rgb) -> Rgb {
        cadcraft_color::display_rgb(self.color, self.aci7, background)
    }
    /// The opacity to draw with: 255 when opaque, down to 26 at 90 % transparency.
    pub fn alpha(&self) -> u8 {
        alpha(self.transparency)
    }
}

/// The opacity (0..=255) of a transparency percentage, which is clamped to 0..=90 first.
pub fn alpha(transparency: u8) -> u8 {
    let t = u32::from(transparency.min(MAX_TRANSPARENCY));
    u8::try_from((255 * (100 - t) + 50) / 100).unwrap_or(u8::MAX)
}

/// The most transparent an object can be, in percent.
pub const MAX_TRANSPARENCY: u8 = 90;

impl DisplayList {
    /// Add what `other` draws (built for the same drawing, in the same coordinates) after what
    /// this list draws: a plot stamp, say.
    pub fn append(&mut self, other: DisplayList) {
        append(self, other);
    }

    /// Keep only the primitives that reach into `area` (same coordinates as the list): what a
    /// plot of a window draws. Infinite lines are kept (they are cut where they are drawn); text
    /// glyphs, layers and pens follow their primitives. The vertex and triangle arrays are
    /// compacted, so a small window of a large drawing writes and rasterises only its part.
    pub fn retain_within(&mut self, area: &Bounds2) {
        if area.is_empty() || !area.min.is_finite() || !area.max.is_finite() {
            return;
        }
        let keep: Vec<bool> = self
            .prims
            .iter()
            .map(|p| matches!(p.kind, Kind::Infinite { .. }) || Bounds2::from_points(self.points(p).iter().copied()).intersects(area))
            .collect();
        if keep.iter().all(|k| *k) {
            return;
        }
        let (mut prims, mut verts, mut tris) = (Vec::new(), Vec::new(), Vec::new());
        let (mut layers, mut pens) = (Vec::new(), Vec::new());
        // The new index of each old primitive that is kept.
        let mut moved: Vec<Option<u32>> = Vec::with_capacity(self.prims.len());
        for (i, (p, k)) in self.prims.iter().zip(&keep).enumerate() {
            let tri = matches!(p.kind, Kind::Tris | Kind::Mask);
            let (src, dst) = if tri { (&self.tris, &mut tris) } else { (&self.verts, &mut verts) };
            let (Ok(index), Ok(start), true) = (u32::try_from(prims.len()), u32::try_from(dst.len()), *k) else {
                moved.push(None);
                continue;
            };
            let from = p.start as usize;
            dst.extend_from_slice(src.get(from..from.saturating_add(p.len as usize)).unwrap_or(&[]));
            if let Some(pen) = self.pens.get(i) {
                pens.resize(prims.len(), Pen::default());
                pens.push(*pen);
            }
            prims.push(DPrim { start, ..*p });
            if let Some(l) = self.prim_layers.get(i) {
                layers.push(*l);
            }
            moved.push(Some(index));
        }
        self.texts.retain_mut(|t| {
            if t.prim >= PlotText::CLIPPED {
                return t.bounds.intersects(area);
            }
            match moved.get(t.prim as usize).copied().flatten() {
                Some(i) => {
                    t.prim = i;
                    true
                }
                None => false,
            }
        });
        (self.prims, self.verts, self.tris, self.prim_layers, self.pens) = (prims, verts, tris, layers, pens);
    }
    pub fn segment_count(&self) -> usize {
        self.prims.iter().filter(|p| p.kind == Kind::Polyline).map(|p| p.len.saturating_sub(1) as usize).sum()
    }
    /// The polyline points of a primitive.
    pub fn points(&self, p: &DPrim) -> &[Vec2] {
        match p.kind {
            Kind::Tris | Kind::Mask => self.tris.get(p.start as usize..(p.start + p.len) as usize).unwrap_or(&[]),
            _ => self.verts.get(p.start as usize..(p.start + p.len) as usize).unwrap_or(&[]),
        }
    }
    /// The boundary of a filled primitive ([`Kind::Tris`], [`Kind::Mask`]) as closed polylines,
    /// for highlighting it (the bounding box of a very large one); empty for other kinds.
    pub fn fill_outlines(&self, p: &DPrim) -> Vec<Vec<Vec2>> {
        match p.kind {
            Kind::Tris | Kind::Mask => outline::fill_outlines(self.points(p)),
            _ => Vec::new(),
        }
    }
    /// The boundary of a filled primitive as [`DisplayList::fill_outlines`] gives it, but the real one
    /// of a very large fill too, for picking and selecting it. Only past 2 million triangle
    /// vertices, as a very long wide polyline can have, is it still the bounding box.
    pub fn fill_boundary(&self, p: &DPrim) -> Vec<Vec<Vec2>> {
        match p.kind {
            Kind::Tris | Kind::Mask => outline::fill_boundary(self.points(p)),
            _ => Vec::new(),
        }
    }
    /// [`DisplayList::fill_boundary`] inside `win`: what lies in `win` of the boundary of the
    /// region filled. Only the triangles whose box meets `win` are outlined: an edge in `win`
    /// belongs only to such triangles, so it is boundary here when it is in the whole outline,
    /// and the edges left by the others lie on them, outside `win`. A pick near a point outlines
    /// the part of a wide polyline of twenty thousand vertices around it, not all of it.
    pub fn fill_boundary_near(&self, p: &DPrim, win: &Bounds2) -> Vec<Vec<Vec2>> {
        match p.kind {
            Kind::Tris | Kind::Mask => {
                let near: Vec<Vec2> = self
                    .points(p)
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .filter(|t| Bounds2::from_points(t.iter().copied()).intersects(win))
                    .flatten()
                    .copied()
                    .collect();
                outline::fill_boundary(&near)
            }
            _ => Vec::new(),
        }
    }
}

/// Append `src` to `dst`: its primitives index into `dst`'s vertex and triangle arrays.
pub(crate) fn append(dst: &mut DisplayList, src: DisplayList) {
    let (verts, tris, prims) = (dst.verts.len() as u32, dst.tris.len() as u32, dst.prims.len() as u32);
    let images = dst.images.len() as u32;
    let src_prims = src.prims.len();
    // Pens are parallel to the primitives, with missing entries meaning "use object".
    if !src.pens.is_empty() {
        dst.pens.resize(dst.prims.len(), Pen::default());
    }
    dst.prims.extend(src.prims.into_iter().map(|mut p| {
        p.start += if matches!(p.kind, Kind::Tris | Kind::Mask) { tris } else { verts };
        if let Kind::Image { index } = &mut p.kind {
            *index = index.saturating_add(images);
        }
        p
    }));
    dst.images.extend(src.images);
    dst.verts.extend(src.verts);
    dst.tris.extend(src.tris);
    // Layers are parallel to the primitives too: when either list has them, a primitive without
    // one gets NO_LAYER, so every later primitive keeps its own layer.
    if !src.prim_layers.is_empty() || !dst.prim_layers.is_empty() {
        dst.prim_layers.resize(prims as usize, NO_LAYER);
        dst.prim_layers.extend(src.prim_layers.into_iter().take(src_prims));
        dst.prim_layers.resize(prims as usize + src_prims, NO_LAYER);
    }
    dst.texts.extend(src.texts.into_iter().map(|mut t| {
        if t.prim < PlotText::CLIPPED {
            t.prim += prims;
        }
        t
    }));
    dst.pens.extend(src.pens);
    dst.bounds = dst.bounds.union(&src.bounds);
    dst.expanded = dst.expanded.saturating_add(src.expanded);
    dst.truncated |= src.truncated;
    dst.undashed = dst.undashed.saturating_add(src.undashed);
}
