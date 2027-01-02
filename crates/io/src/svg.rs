//! SVG export of a space (vector, for the web and documents).

use cadcraft_color::Rgb;
use cadcraft_doc::{Drawing, Space};
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::Kind;

/// The background of an SVG export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SvgBackground {
    /// A white page rectangle behind the drawing, as before.
    #[default]
    White,
    /// No page background: the SVG is transparent wherever nothing is drawn.
    Transparent,
}

impl SvgBackground {
    /// Parse `white` or `transparent` (case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("white") {
            Some(Self::White)
        } else if s.eq_ignore_ascii_case("transparent") {
            Some(Self::Transparent)
        } else {
            None
        }
    }

    /// The option name (`white` or `transparent`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::White => "white",
            Self::Transparent => "transparent",
        }
    }
}

/// How an SVG export is written.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SvgOptions {
    pub background: SvgBackground,
    /// Millimetres per drawing unit, to write the picture at its true size for a cutter: `width`
    /// and `height` in millimetres, no margin around the drawing, only the layers that plot.
    /// `None` writes a picture for the screen, 1600 px wide with a margin.
    pub true_size: Option<f64>,
}

/// [`SvgOptions`] and how the objects are grouped, for [`crate::write_framed_noted_with_layers`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SvgLayerOptions {
    pub svg: SvgOptions,
    /// Write each layer's objects in one named group, for programs that give a layer its own
    /// operation. Needs [`SvgOptions::true_size`].
    pub layer_groups: bool,
}

/// Export with a white background (colour 7 prints black), fitted to the extents.
pub fn export(d: &Drawing, space: &Space) -> String {
    export_window(d, space, None)
}

/// [`export`] with `background`.
pub fn export_with_background(d: &Drawing, space: &Space, background: SvgBackground) -> String {
    export_window_with_background(d, space, None, background)
}

/// Export showing exactly `window` (the `viewBox`; geometry outside it is clipped by the viewer),
/// or the extents with a 2% margin when `window` is `None`. Objects are drawn with their
/// transparency, as on screen.
pub fn export_window(d: &Drawing, space: &Space, window: Option<Bounds2>) -> String {
    export_window_with(d, space, window, true)
}

/// [`export_window`] with `background`.
pub fn export_window_with_background(d: &Drawing, space: &Space, window: Option<Bounds2>, background: SvgBackground) -> String {
    export_noted_with(d, space, window, true, background).0
}

/// [`export_window`], also returning what it left out because of a render limit or drew
/// continuous because of a dash limit (a [`crate::PlotLoss`]).
pub fn export_window_noted(d: &Drawing, space: &Space, window: Option<Bounds2>) -> (String, crate::PlotLoss) {
    export_noted(d, space, window, true)
}

/// [`export_window`], drawing transparency only when `transparency` is on.
pub fn export_window_with(d: &Drawing, space: &Space, window: Option<Bounds2>, transparency: bool) -> String {
    export_noted(d, space, window, transparency).0
}

/// [`export_window_with`] and the list's [`crate::PlotLoss`].
pub(crate) fn export_noted(d: &Drawing, space: &Space, window: Option<Bounds2>, transparency: bool) -> (String, crate::PlotLoss) {
    export_noted_with(d, space, window, transparency, SvgBackground::White)
}

/// [`export_noted`] with `background`.
pub fn export_noted_with(
    d: &Drawing,
    space: &Space,
    window: Option<Bounds2>,
    transparency: bool,
    background: SvgBackground,
) -> (String, crate::PlotLoss) {
    let output = render(d, space, window, transparency, background);
    (output.svg, output.loss)
}

pub(super) struct Output {
    pub svg: String,
    pub loss: crate::PlotLoss,
    pub has_geometry: bool,
    /// Grouping by layer moved a fill, an image or a mask before or after other objects, so what it
    /// hides may differ.
    pub covers_moved: bool,
}

pub(super) fn render(d: &Drawing, space: &Space, window: Option<Bounds2>, transparency: bool, background: SvgBackground) -> Output {
    let list = cadcraft_render::build(d, space, &cadcraft_render::Options { transparency, curves: true, ..cadcraft_render::Options::default() });
    render_list(&list, window, None, background, None, None, None)
}

/// The export at its true size, `mm` millimetres per drawing unit ([`SvgOptions::true_size`]), or
/// an error when the picture has no size or one that numbers can't hold.
pub(super) fn render_true_size(d: &Drawing, space: &Space, window: Option<Bounds2>, options: SvgLayerOptions, mm: f64) -> crate::Result<Output> {
    /// 1000 km: no part is as large, and the numbers still hold a hundredth of a millimetre.
    const MAX_MM: f64 = 1e9;
    let window = window.filter(|w| !w.is_empty());
    // Curves within 0.01 mm of their true shape. The curves keep their own limit of a millionth of
    // the radius (more than that only on one over 10 m) and of the points along a spline.
    let default = cadcraft_render::Options::default();
    let tolerance = default.tolerance.min(0.01 / mm);
    let list = cadcraft_render::build_plot(d, space, &cadcraft_render::Options { transparency: true, tolerance, curves: true, ..default });
    // A cutter would make a part with pieces missing, or cut dashes as one line.
    if list.truncated {
        return Err(crate::IoError::Format("the drawing has too much detail to write all of it at its true size".into()));
    }
    let area = window.unwrap_or(list.bounds);
    if area.is_empty() {
        return Err(crate::IoError::Format("nothing that plots has a size, so there is no true size to write".into()));
    }
    // A viewer draws nothing of a picture without a height, such as that of one horizontal line.
    let least = 1.0 / mm;
    let grow = Vec2::new((least - area.width()).max(0.0) / 2.0, (least - area.height()).max(0.0) / 2.0);
    let area = Bounds2 { min: area.min - grow, max: area.max + grow };
    let (short, long) = (area.width().min(area.height()), area.width().max(area.height()));
    // The writer takes sides under 1e-9 units as none; far from the origin the numbers are too
    // coarse to widen a short side.
    if !(short > 1e-8 && short * mm > 0.999 && long * mm <= MAX_MM) {
        return Err(crate::IoError::Format(
            "the drawing is too large, too small or too far from the origin for its true size in millimetres; check its unit (UNITS)".into(),
        ));
    }
    let layers = options.layer_groups.then_some(d.layers.as_slice());
    Ok(render_list(&list, Some(area), None, options.svg.background, None, Some(mm), layers))
}

/// Opacity for a transparent primitive, a transparent wipeout's mask included (none for an
/// opaque one).
/// The part of the line (a ray from `base`, or both ways) through `base` along `dir` that lies in
/// the box `lo`..`hi`, as its two ends, or `None` when it has no finite part there. Every sum is
/// of a point in the box and a distance inside it, so none overflows when the box is finite.
fn clip_infinite(base: Vec2, dir: Vec2, lo: Vec2, hi: Vec2, ray: bool) -> Option<(Vec2, Vec2)> {
    let (mut t0, mut t1) = (if ray { 0.0 } else { f64::NEG_INFINITY }, f64::INFINITY);
    for (p, d, l, h) in [(base.x, dir.x, lo.x, hi.x), (base.y, dir.y, lo.y, hi.y)] {
        if d == 0.0 {
            if !(l..=h).contains(&p) {
                return None;
            }
        } else {
            let (a, b) = ((l - p) / d, (h - p) / d);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
    }
    if !(t0 <= t1 && t0.is_finite() && t1.is_finite()) {
        return None;
    }
    let (a, e) = (base + dir * t0, base + dir * t1);
    (a.is_finite() && e.is_finite()).then_some((a, e))
}

fn opacity(p: &cadcraft_render::DPrim) -> Option<String> {
    (p.transparency != 0).then(|| format!("{:.2}", f64::from(p.alpha()) / 255.0))
}

/// Write a display list (as [`export_window`] does for a space's own) on a white background.
pub fn export_list(list: &cadcraft_render::DisplayList, window: Option<Bounds2>) -> String {
    export_list_with(list, window, None, SvgBackground::White)
}

/// [`export_list`] with `background`; without a page background (transparent), no full-page white
/// rectangle is written, so empty areas stay transparent and the drawing shows through.
pub fn export_list_with_background(list: &cadcraft_render::DisplayList, window: Option<Bounds2>, background: SvgBackground) -> String {
    export_list_with(list, window, None, background)
}

/// [`export_list_with_background`] clipping the drawing to `polygon`, if given.
pub fn export_list_with(
    list: &cadcraft_render::DisplayList,
    window: Option<Bounds2>,
    polygon: Option<&[cadcraft_geom::Vec2]>,
    background: SvgBackground,
) -> String {
    render_list(list, window, polygon, background, None, None, None).svg
}

/// Write a plot. Pass millimetres per display-list unit when plotting with lineweights,
/// or `None` to use the legacy SVG hairline for all strokes.
pub(crate) fn export_plot_list(
    list: &cadcraft_render::DisplayList,
    window: Option<Bounds2>,
    polygon: Option<&[cadcraft_geom::Vec2]>,
    background: SvgBackground,
    mm_per_unit: Option<f64>,
) -> String {
    render_list(list, window, polygon, background, mm_per_unit, None, None).svg
}

/// The primitives of `list` with those of one layer together ([`cadcraft_render::DisplayList::prim_layers`]),
/// the layers in the order of their first primitive ([`render_list`] puts them in the order of the
/// first that writes an element). A layer that isn't in the table counts as 0.
fn by_layer<'a>(list: &cadcraft_render::DisplayList, layers: &'a [cadcraft_doc::Layer]) -> Vec<(&'a str, Vec<usize>)> {
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    let mut places = std::collections::HashMap::new();
    for i in 0..list.prims.len() {
        let layer = list.prim_layers.get(i).and_then(|l| layers.get(*l as usize)).map_or("0", |l| l.name.as_str());
        let place = *places.entry(layer).or_insert_with(|| {
            groups.push((layer, Vec::new()));
            groups.len() - 1
        });
        if let Some((_, prims)) = groups.get_mut(place) {
            prims.push(i);
        }
    }
    groups
}

/// Whether the primitives written in `order` have one that covers others (a fill, an image, a
/// mask) on the other side of some of them than in the drawing. Letters don't count: they hide
/// next to nothing, and nearly every drawing has them.
fn covers_moved(list: &cadcraft_render::DisplayList, order: &[usize]) -> bool {
    let letters: std::collections::HashSet<usize> = list.texts.iter().map(|t| t.prim as usize).collect();
    let covers =
        |i: usize| list.prims.get(i).is_some_and(|p| matches!(p.kind, Kind::Tris | Kind::Mask | Kind::Image { .. })) && !letters.contains(&i);
    // One drawn later stands before it, or one drawn earlier after it.
    let (mut latest, mut earliest) = (0, usize::MAX);
    order.iter().any(|&i| {
        latest = latest.max(i);
        latest > i && covers(i)
    }) || order.iter().rev().any(|&i| {
        earliest = earliest.min(i);
        earliest < i && covers(i)
    })
}

/// `true_size` is millimetres per display-list unit when the picture states its size; `layers`
/// is the drawing's layer table when each layer gets a group of its own.
fn render_list(
    list: &cadcraft_render::DisplayList,
    window: Option<Bounds2>,
    polygon: Option<&[cadcraft_geom::Vec2]>,
    background: SvgBackground,
    mm_per_unit: Option<f64>,
    true_size: Option<f64>,
    layers: Option<&[cadcraft_doc::Layer]>,
) -> Output {
    let window = window.filter(|w| !w.is_empty());
    let b = window.unwrap_or(list.bounds);
    // A single point (or a zero-size window) has no extent: show a unit box centred on it.
    let point = !b.is_empty() && b.width().max(b.height()) <= 1e-9;
    let (w, h) = if b.is_empty() {
        (1.0, 1.0)
    } else if point {
        (0.0, 0.0)
    } else {
        (b.width().max(1e-9), b.height().max(1e-9))
    };
    let m = if point {
        0.5
    } else if window.is_some() {
        0.0
    } else {
        (w.max(h)) * 0.02
    };
    let (x0, y1) = if b.is_empty() { (0.0, 1.0) } else { (b.min.x - m, b.max.y + m) };
    let vw = w + 2.0 * m;
    let vh = h + 2.0 * m;
    let stroke = vw.max(vh) / 1500.0;
    // On a large part at its true size that would be a band, not a line.
    let stroke = true_size.map_or(stroke, |mm| stroke.min(0.1 / mm));
    // Decimals: at least 6, more when the stroke would otherwise lose its leading digits.
    let dp = (3.0 - stroke.log10().floor()).clamp(6.0, 15.0) as usize;
    use craft_svg::write::{SvgWriter, num};
    let mut writer = SvgWriter::fragment();
    let mut root = writer.root();
    if layers.is_some() {
        root = root.attr("xmlns:inkscape", "http://www.inkscape.org/namespaces/inkscape");
    }
    root.attr("viewBox", format!("0 0 {} {}", num(vw, dp), num(vh, dp)))
        .attr("width", true_size.map_or_else(|| "1600".to_owned(), |mm| format!("{}mm", num(vw * mm, 6))))
        .attr("height", true_size.map_or_else(|| format!("{:.0}", 1600.0 * (vh / vw)), |mm| format!("{}mm", num(vh * mm, 6))))
        .open();
    if background == SvgBackground::White {
        writer.tag("rect").attr("width", "100%").attr("height", "100%").attr("fill", "white").empty();
    }
    let white = Rgb(255, 255, 255);
    let tx = |x: f64| x - x0;
    let ty = |y: f64| y1 - y;
    let clipped = polygon.is_some();
    if let Some(poly) = polygon {
        let points = craft_svg::drawing_write::points(poly.iter().map(|q| [tx(q.x), ty(q.y)]), dp);
        writer.tag("clipPath").attr("id", "twist-window").open();
        writer.tag("polygon").attr("points", points).empty();
        writer.close();
        writer.tag("g").attr("clip-path", "url(#twist-window)").open();
    }
    // Count only what the primitive loop writes. The page and clip are not drawing
    // geometry, and some primitives (such as a picture without area) write no SVG element. A
    // wipeout's white mask alone leaves the page looking blank, so masks don't count either.
    let mut geometry_bytes = 0;
    let mut pictures = Pictures::default();
    // Without layer groups: everything as one run, in drawing order.
    let groups = layers.map_or_else(|| vec![("0", (0..list.prims.len()).collect())], |layers| by_layer(list, layers));
    // With layer groups: for each layer that wrote an element, its name, the primitives that wrote
    // one and the elements, to be put in the order of the first element written.
    let mut layered = Vec::new();
    for (name, prims) in &groups {
        // A layer's elements are written apart first: one with none, such as a construction line
        // that misses the picture, gets no group.
        let page = layers.is_some().then(|| std::mem::replace(&mut writer, SvgWriter::fragment()));
        let mut drawn = Vec::new();
        for (i, p) in prims.iter().filter_map(|i| Some((*i, list.prims.get(*i)?))) {
            let before = writer.len();
            let c = p.display_rgb(white).hex();
            let op = opacity(p);
            let pts = list.points(p);
            let stroke_width = || {
                // SVG cannot draw a zero-width stroke. Use a thin paper width for 0.00 mm
                // when lineweights are enabled, independent of the viewBox or paper size.
                const ZERO_LINEWEIGHT_MM: f64 = 0.01;
                let paper_width = if p.lw == 0.0 { ZERO_LINEWEIGHT_MM } else { f64::from(p.lw) };
                let width = mm_per_unit.filter(|mm| *mm > 0.0 && mm.is_finite()).map(|mm| paper_width / mm).filter(|w| *w > 0.0 && w.is_finite());
                let Some(width) = width else { return num(stroke, dp).to_string() };
                // Widths in plot units can be much smaller than the legacy hairline.
                // Give them enough digits of their own, using SVG's exponent notation
                // when fixed decimals would need more than the writer's precision cap.
                let places = 6.0 - width.log10().floor();
                if places > 15.0 { format!("{width:.6e}") } else { num(width, dp.max(places as usize)).to_string() }
            };
            match p.kind {
                Kind::Polyline => {
                    // A circle, an arc or a spline is written as itself, not as its points.
                    let curve = list.curve(p).and_then(|curve| crate::svg_curves::path(curve, |q| [tx(q.x), ty(q.y)], dp));
                    let mut tag = writer.tag(if curve.is_some() { "path" } else { "polyline" }).attr("fill", "none").attr("stroke", &c);
                    if let Some(op) = &op {
                        tag = tag.attr("opacity", op);
                    }
                    let tag = tag.attr("stroke-width", stroke_width()).attr("stroke-linecap", "round").attr("stroke-linejoin", "round");
                    match curve {
                        Some(d) => tag.attr("d", d).empty(),
                        None => tag.attr("points", craft_svg::drawing_write::points(pts.iter().map(|q| [tx(q.x), ty(q.y)]), dp)).empty(),
                    }
                }
                Kind::Tris | Kind::Mask => {
                    let c = if p.kind == Kind::Mask { white.hex() } else { c };
                    let triangles = pts
                        .chunks(3)
                        .filter_map(|t| if let [a, b, c] = t { Some([[tx(a.x), ty(a.y)], [tx(b.x), ty(b.y)], [tx(c.x), ty(c.y)]]) } else { None });
                    let path = craft_svg::drawing_write::triangles(triangles, dp);
                    let mut tag = writer.tag("path").attr("fill", &c);
                    if let Some(op) = &op {
                        tag = tag.attr("opacity", op);
                    }
                    tag.attr("d", path).empty();
                }
                Kind::Image { index } => {
                    if let Some(img) = list.images.get(index as usize) {
                        pictures.draw(&mut writer, img, img.opacity(p.alpha()), |q| [tx(q.x), ty(q.y)], dp);
                    }
                }
                Kind::Point => {
                    if let Some(q) = pts.first() {
                        let mut tag = writer
                            .tag("circle")
                            .attr("cx", num(tx(q.x), dp))
                            .attr("cy", num(ty(q.y), dp))
                            .attr("r", num(stroke, dp))
                            .attr("fill", &c);
                        if let Some(op) = &op {
                            tag = tag.attr("opacity", op);
                        }
                        tag.empty();
                    }
                }
                Kind::Infinite { ray } => {
                    if let (Some(bp), Some(dir)) = (pts.first(), pts.get(1)) {
                        // Cut the line to the picture, plus room for its stroke, in picture coordinates:
                        // nothing is added to a far coordinate, so no sum can overflow (the writer
                        // would write an infinity as 0), however large the picture is.
                        let paper_width = if p.lw == 0.0 { 0.01 } else { f64::from(p.lw) };
                        let width = mm_per_unit
                            .filter(|mm| *mm > 0.0 && mm.is_finite())
                            .map(|mm| paper_width / mm)
                            .filter(|w| w.is_finite())
                            .unwrap_or(stroke);
                        let margin = (vw.max(vh) * 0.05).max(2.0 * width).min(f64::MAX / 4.0);
                        let base = Vec2::new(tx(bp.x), ty(bp.y));
                        let (lo, hi) = (Vec2::new(-margin, -margin), Vec2::new((vw + margin).min(f64::MAX), (vh + margin).min(f64::MAX)));
                        // A line with no finite part in the picture is not drawn.
                        let Some((a, e)) = clip_infinite(base, Vec2::new(dir.x, -dir.y), lo, hi, ray) else { continue };
                        let mut tag = writer
                            .tag("line")
                            .attr("x1", num(a.x, dp))
                            .attr("y1", num(a.y, dp))
                            .attr("x2", num(e.x, dp))
                            .attr("y2", num(e.y, dp))
                            .attr("stroke", &c);
                        if let Some(op) = &op {
                            tag = tag.attr("opacity", op);
                        }
                        tag.attr("stroke-width", stroke_width()).empty();
                    }
                }
            }
            if layers.is_some() && writer.len() > before {
                drawn.push(i);
            }
            if p.kind != Kind::Mask {
                geometry_bytes += writer.len() - before;
            }
        }
        if let Some(page) = page {
            let elements = std::mem::replace(&mut writer, page);
            if !elements.is_empty() {
                layered.push((*name, drawn, elements));
            }
        }
    }
    // The groups in the order in which their layers first write an element, so that a layer whose
    // first primitive writes nothing (a construction line off the picture) doesn't go first. A
    // group's primitives are in drawing order, so the first of them is the layer's first.
    layered.sort_by_key(|(_, drawn, _)| drawn.first().copied());
    let mut drawn = Vec::new();
    for (number, (name, prims, elements)) in layered.into_iter().enumerate() {
        let tag = writer.tag("g").attr("id", format!("layer-{}", number + 1));
        tag.attr("inkscape:groupmode", "layer").attr("inkscape:label", name).open();
        writer.raw(elements.as_str());
        writer.close();
        drawn.extend(prims);
    }
    let has_geometry = geometry_bytes > 0;
    if clipped {
        writer.close();
    }
    writer.close();
    Output { svg: writer.finish(), loss: crate::PlotLoss::of(list), has_geometry, covers_moved: covers_moved(list, &drawn) }
}

/// The raster images written so far. The pixels of one drawn several times (through several
/// viewports, say) are in the file once.
#[derive(Default)]
struct Pictures {
    /// Address of the pixels, for the id `picture-N`.
    written: Vec<(*const cadcraft_doc::Raster, cadcraft_render::Tone)>,
    clips: usize,
}

impl Pictures {
    /// Draw `img`, cut to its clip outlines, `at` being where a drawing point goes on the page.
    fn draw(
        &mut self,
        writer: &mut craft_svg::write::SvgWriter,
        img: &cadcraft_render::DImage,
        opacity: f32,
        at: impl Fn(cadcraft_geom::Vec2) -> [f64; 2],
        dp: usize,
    ) {
        use craft_svg::write::num;
        let [o, r, _, d] = img.corners().map(&at);
        // Nothing of a picture without area shows, nor of one cut to an outline without area.
        let area = (r[0] - o[0]) * (d[1] - o[1]) - (r[1] - o[1]) * (d[0] - o[0]);
        if !area.is_finite() || area == 0.0 || !img.clips.iter().all(|c| encloses(c.iter().map(|q| at(*q)))) {
            return;
        }
        // Nor of one that its outlines leave nothing of, or that is faded away.
        let shown = img.clips.iter().fold(Bounds2::from_points(img.corners()), |b, c| {
            let c = Bounds2::from_points(c.iter().copied());
            Bounds2 { min: b.min.max(c.min), max: b.max.min(c.max) }
        });
        if opacity <= 0.0 || shown.min.x >= shown.max.x || shown.min.y >= shown.max.y {
            return;
        }
        let key = (std::sync::Arc::as_ptr(&img.raster), img.tone);
        let id = match self.written.iter().position(|k| *k == key) {
            Some(id) => id,
            None => {
                let Some(png) = crate::pdf::encode_png(&img.raster, img.tone) else { return };
                writer.tag("defs").open();
                // One unit wide and high; each use of it sets the size.
                writer
                    .tag("image")
                    .attr("id", format!("picture-{}", self.written.len()))
                    .attr("width", "1")
                    .attr("height", "1")
                    .attr("preserveAspectRatio", "none")
                    .attr("href", format!("data:image/png;base64,{}", craft_mime::base64::STANDARD.encode(png)))
                    .empty();
                writer.close();
                self.written.push(key);
                self.written.len() - 1
            }
        };
        // Each outline narrows the ones around it.
        for outline in &img.clips {
            let clip = format!("picture-clip-{}", self.clips);
            self.clips += 1;
            let points = craft_svg::drawing_write::points(outline.iter().map(|q| at(*q)), dp);
            writer.tag("clipPath").attr("id", &clip).open();
            writer.tag("polygon").attr("clip-rule", "evenodd").attr("points", points).empty();
            writer.close();
            writer.tag("g").attr("clip-path", format!("url(#{clip})")).open();
        }
        let m = [r[0] - o[0], r[1] - o[1], d[0] - o[0], d[1] - o[1], o[0], o[1]].map(|v| num(v, dp).to_string()).join(" ");
        let mut tag = writer.tag("use").attr("href", format!("#picture-{id}")).attr("transform", format!("matrix({m})"));
        if opacity < 1.0 {
            tag = tag.attr("opacity", format!("{opacity:.2}"));
        }
        tag.empty();
        for _ in &img.clips {
            writer.close();
        }
    }
}

/// Whether an outline can have something inside it: its points are finite and not all on one line.
fn encloses(outline: impl Iterator<Item = [f64; 2]>) -> bool {
    let points: Vec<[f64; 2]> = outline.collect();
    let Some(a) = points.first() else { return false };
    let Some(b) = points.iter().find(|p| *p != a) else { return false };
    points.iter().all(|p| p.iter().all(|v| v.is_finite())) && points.iter().any(|p| (b[0] - a[0]) * (p[1] - a[1]) != (b[1] - a[1]) * (p[0] - a[0]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{Common, Drawing, EntityKind, Line, Space};
    use cadcraft_geom::{Vec2, Vec3};

    const PAGE_RECT: &str = r#"width="100%" height="100%" fill="white""#;

    fn drawing() -> Drawing {
        let mut d = Drawing::new_metric();
        let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 5.0, 0.0) });
        d.add(&Space::Model, Common::default(), line).unwrap();
        d
    }

    #[test]
    fn the_default_svg_export_keeps_the_white_page_rectangle() {
        let svg = export(&drawing(), &Space::Model);
        assert!(svg.contains(PAGE_RECT), "{svg}");
        assert!(svg.contains("<polyline"), "the drawing is written");
    }

    #[test]
    fn a_transparent_svg_export_omits_the_white_page_rectangle() {
        let svg = export_with_background(&drawing(), &Space::Model, SvgBackground::Transparent);
        assert!(!svg.contains(PAGE_RECT), "{svg}");
        assert!(!svg.contains(r#"fill="white""#), "no white page fill in the transparent export: {svg}");
        assert!(svg.contains("<polyline"), "the drawing is still written");
    }

    fn true_size(d: &Drawing, mm: f64) -> String {
        render_true_size(
            d,
            &Space::Model,
            None,
            SvgLayerOptions { svg: SvgOptions { background: SvgBackground::Transparent, true_size: None }, ..SvgLayerOptions::default() },
            mm,
        )
        .unwrap()
        .svg
    }

    /// The numbers of the root's `width`, `height` (millimetres) and `viewBox` size.
    fn sizes(svg: &str) -> [f64; 4] {
        let attr = |name: &str| svg.split(&format!("{name}=\"")).nth(1).unwrap().split('"').next().unwrap();
        let view: Vec<f64> = attr("viewBox").split(' ').map(|v| v.parse().unwrap()).collect();
        let mm = |name| attr(name).strip_suffix("mm").unwrap().parse().unwrap();
        [mm("width"), mm("height"), view[2], view[3]]
    }

    #[test]
    fn a_true_size_export_states_the_drawings_millimetres() {
        let mut d = Drawing::new_metric();
        let circle = EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::new(500.0, 500.0, 0.0), radius: 2.0 });
        d.add(&Space::Model, Common::default(), circle).unwrap();
        let near = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02);
        assert!(near(sizes(&true_size(&d, 1.0)), [4.0, 4.0, 4.0, 4.0]), "no margin");
        let inches = true_size(&d, 25.4);
        assert!(near(sizes(&inches), [101.6, 101.6, 4.0, 4.0]), "{:?}", sizes(&inches));
        assert!(!inches.contains("rect"));
    }

    #[test]
    fn a_true_size_export_of_a_flat_drawing_has_a_height() {
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(100.0, 0.0, 0.0) })).unwrap();
        let [w, h, vw, vh] = sizes(&true_size(&d, 1.0));
        assert!(w == vw && h == vh && h > 0.0 && (w - 100.0).abs() < 1e-6, "{w} {h} {vw} {vh}");
    }

    #[test]
    fn a_drawing_without_a_true_size_is_refused() {
        let refused = |d: &Drawing, mm: f64| render_true_size(d, &Space::Model, None, SvgLayerOptions::default(), mm).is_err();
        assert!(refused(&Drawing::new_metric(), 1.0), "empty");
        assert!(refused(&drawing(), 3e19), "ten parsecs");
        let line = |y: f64, x: f64| {
            let mut d = Drawing::new_metric();
            let line = EntityKind::Line(Line { a: Vec3::new(-x, y, 0.0), b: Vec3::new(x, y, 0.0) });
            d.add(&Space::Model, Common::default(), line).unwrap();
            d
        };
        assert!(refused(&line(1e17, 100.0), 1.0), "no room for a height that far away");
        assert!(refused(&line(0.0, 1e308), 1.0), "overflow");
    }

    /// Dashes past the limit are drawn as one line, which a cutter would cut.
    #[test]
    fn a_true_size_export_with_detail_left_out_is_refused() {
        let export = |x: f64| {
            let mut d = Drawing::new_metric();
            d.linetypes.push(cadcraft_doc::Linetype::simple("PERFORATED", "", &[2.0, -1.0]));
            let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(x, 0.0, 0.0) });
            d.add(&Space::Model, Common { linetype: "PERFORATED".into(), ..Common::default() }, line).unwrap();
            render_true_size(&d, &Space::Model, None, SvgLayerOptions::default(), 1.0)
        };
        assert!(export(100.0).is_ok());
        assert!(export(3e7).is_err());
    }

    #[test]
    fn a_layer_that_does_not_plot_leaves_true_size_curves_as_fine() {
        let points = |far: bool| {
            let mut d = Drawing::new_metric();
            // A dashed spline still goes out as points, so their number tells how fine it is.
            d.linetypes.push(cadcraft_doc::Linetype::simple("PERFORATED", "", &[0.5, -0.25]));
            let control = [(0.0, 0.0), (1.0, 2.0), (2.0, -2.0), (3.0, 0.0)].map(|(x, y)| Vec2::new(x, y)).to_vec();
            let spline = EntityKind::Spline(cadcraft_geom::Spline::from_control(control, 3));
            d.add(&Space::Model, Common { linetype: "PERFORATED".into(), ..Common::default() }, spline).unwrap();
            if far {
                add_unplotted(&mut d, 1e6);
            }
            true_size(&d, 1000.0).matches(',').count()
        };
        assert_eq!(points(true), points(false));
    }

    /// A line to `x` on a layer that does not plot.
    fn add_unplotted(d: &mut Drawing, x: f64) {
        let mut layer = d.layer("0").unwrap().clone();
        (layer.name, layer.plot) = ("Notes".into(), false);
        d.layers.push(layer);
        let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(x, 5.0, 0.0) });
        d.add(&Space::Model, Common { layer: "Notes".into(), ..Common::default() }, line).unwrap();
    }

    #[test]
    fn a_true_size_export_leaves_out_layers_that_do_not_plot() {
        let mut d = drawing();
        add_unplotted(&mut d, 900.0);
        assert!((sizes(&true_size(&d, 1.0))[0] - 10.0).abs() < 1e-6);
    }

    #[test]
    fn a_transparent_window_export_of_an_empty_list_has_no_page_rectangle() {
        let empty = cadcraft_render::DisplayList::default();
        let white = export_list(&empty, None);
        assert!(white.contains(PAGE_RECT), "{white}");
        let clear = export_list_with_background(&empty, None, SvgBackground::Transparent);
        assert!(!clear.contains("rect"), "{clear}");
    }

    #[test]
    fn a_transparent_export_keeps_a_wipeout_mask_fill() {
        let mut d = drawing();
        let boundary = vec![Vec2::ZERO, Vec2::new(4.0, 0.0), Vec2::new(4.0, 3.0), Vec2::new(0.0, 3.0)];
        d.add(&Space::Model, Common::default(), EntityKind::Wipeout(cadcraft_doc::Wipeout { boundary })).unwrap();
        let svg = export_with_background(&d, &Space::Model, SvgBackground::Transparent);
        assert!(!svg.contains(PAGE_RECT), "the page background is omitted: {svg}");
        assert!(svg.contains(r##"<path fill="#ffffff""##), "the WIPEOUT mask still paints white: {svg}");
    }

    fn wipeout_only(frames: i64) -> Drawing {
        let mut d = Drawing::new_metric();
        let boundary = vec![Vec2::ZERO, Vec2::new(4.0, 0.0), Vec2::new(4.0, 3.0), Vec2::new(0.0, 3.0)];
        d.add(&Space::Model, Common::default(), EntityKind::Wipeout(cadcraft_doc::Wipeout { boundary })).unwrap();
        d.header.set_i64("WIPEOUTFRAME", frames);
        d
    }

    #[test]
    fn a_wipeout_mask_alone_is_not_visible_geometry() {
        let output = render(&wipeout_only(0), &Space::Model, None, true, SvgBackground::White);
        assert!(output.svg.contains(r##"<path fill="#ffffff""##), "the mask is still painted: {}", output.svg);
        assert!(!output.has_geometry, "a white mask on a white page looks blank");
    }

    #[test]
    fn a_wipeout_frame_is_visible_geometry() {
        assert!(render(&wipeout_only(1), &Space::Model, None, true, SvgBackground::White).has_geometry);
    }

    #[test]
    fn a_line_with_a_frameless_wipeout_is_visible_geometry() {
        let mut d = wipeout_only(0);
        let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 5.0, 0.0) });
        d.add(&Space::Model, Common::default(), line).unwrap();
        assert!(render(&d, &Space::Model, None, true, SvgBackground::White).has_geometry);
    }

    /// A cutting program picks an operation by layer: each layer is one group, its objects in it
    /// whatever the drawing order, block contents on layer 0 with their block reference (#2635).
    #[test]
    fn layer_groups_hold_each_layers_objects() {
        let mut d = Drawing::new_metric();
        let line = |x: f64| EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 50.0, 0.0) });
        for name in ["Cut", "Fold"] {
            d.layers.push(cadcraft_doc::Layer::new(name));
        }
        let on = |layer: &str| Common { layer: layer.into(), ..Common::default() };
        for (x, layer) in [(0.0, "Cut"), (10.0, "Fold"), (20.0, "Cut"), (40.0, "0")] {
            d.add(&Space::Model, on(layer), line(x)).unwrap();
        }
        let mut part = cadcraft_doc::Block::new("Part");
        part.entities.push(cadcraft_doc::Entity::new(d.new_handle(), line(30.0)));
        d.blocks.insert("Part".into(), std::sync::Arc::new(part));
        let part = cadcraft_doc::Insert { block: "Part".into(), ..Default::default() };
        d.add(&Space::Model, on("Cut"), EntityKind::Insert(part)).unwrap();
        // Outside the picture: a layer that draws nothing gets no group.
        let guide = cadcraft_doc::RayLine { base: Vec3::new(0.0, 1000.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) };
        d.add(&Space::Model, on("Guides"), EntityKind::XLine(guide)).unwrap();
        let export = |layer_groups| {
            let o = SvgLayerOptions { svg: SvgOptions { background: SvgBackground::Transparent, true_size: None }, layer_groups };
            render_true_size(&d, &Space::Model, None, o, 1.0).unwrap().svg
        };
        let svg = export(true);
        assert_eq!(svg.matches("<g ").count(), 3, "{svg}");
        let back = crate::read(svg.as_bytes(), "parts.svg").unwrap();
        let count = |name: &str| back.model.iter().filter(|e| e.common.layer == name).count();
        assert_eq!((count("Cut"), count("Fold"), count("0")), (3, 1, 1), "{svg}");
        assert!(!export(false).contains("<g "));
    }

    /// A fill that grouping puts over a line drawn on top of it is reported; one that keeps its
    /// place among the other objects is not.
    #[test]
    fn layer_groups_tell_when_a_fill_changes_place() {
        let moved = |order: &[&str]| {
            let mut d = Drawing::new_metric();
            for layer in order {
                let kind = if *layer == "Fill" {
                    EntityKind::Solid(cadcraft_doc::Solid {
                        corners: [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(10.0, 10.0, 0.0)],
                    })
                } else if *layer == "outside" {
                    EntityKind::XLine(cadcraft_doc::RayLine { base: Vec3::new(0.0, 1000.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) })
                } else {
                    EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(20.0, 20.0, 0.0) })
                };
                let layer = if *layer == "outside" { "Cut" } else { layer };
                d.add(&Space::Model, Common { layer: layer.into(), ..Common::default() }, kind).unwrap();
            }
            let o = SvgLayerOptions { layer_groups: true, ..SvgLayerOptions::default() };
            render_true_size(&d, &Space::Model, None, o, 1.0).unwrap().covers_moved
        };
        assert!(moved(&["Cut", "Fill", "Cut"]), "over a line that crossed it");
        assert!(moved(&["Fill", "Cut", "Fill"]), "under a line it covered");
        assert!(!moved(&["Cut", "Fill"]));
        assert!(!moved(&["Cut", "Fold", "Cut"]), "lines cover nothing");
        assert!(!moved(&["Cut", "Fill", "outside"]), "a line outside the picture is not written");
        assert!(!moved(&["outside", "Fill", "Cut"]), "the layer of a line not written does not go first");
    }

    /// The groups follow the first object written for each layer, not the first one drawn.
    #[test]
    fn layer_groups_start_with_the_first_object_written() {
        let mut d = Drawing::new_metric();
        for name in ["Cut", "Fill"] {
            d.layers.push(cadcraft_doc::Layer::new(name));
        }
        let on = |layer: &str| Common { layer: layer.into(), ..Common::default() };
        let outside = cadcraft_doc::RayLine { base: Vec3::new(0.0, 1000.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) };
        d.add(&Space::Model, on("Cut"), EntityKind::XLine(outside)).unwrap();
        let corners = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(10.0, 10.0, 0.0)];
        d.add(&Space::Model, on("Fill"), EntityKind::Solid(cadcraft_doc::Solid { corners })).unwrap();
        d.add(&Space::Model, on("Cut"), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(20.0, 20.0, 0.0) })).unwrap();
        let o = SvgLayerOptions { layer_groups: true, ..SvgLayerOptions::default() };
        let svg = render_true_size(&d, &Space::Model, None, o, 1.0).unwrap().svg;
        let at = |label: &str| svg.find(&format!("inkscape:label=\"{label}\"")).unwrap_or_else(|| panic!("{label} in {svg}"));
        assert!(at("Fill") < at("Cut"), "{svg}");
    }
}
