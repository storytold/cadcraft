//! SVG → Drawing: the static W3C SVG subset that drawing tools emit.
//!
//! Reads shapes (`rect`, rounded corners included, `circle`, `ellipse`, `line`, `polyline`,
//! `polygon`), `path` outlines (`M L H V C S Q T A Z`, absolute and relative), `g` grouping,
//! `transform` on groups and shapes, `viewBox` and unit-bearing `width`/`height`, and Inkscape
//! layers (`inkscape:groupmode="layer"`). Geometry becomes centre-line entities in millimetres
//! with the page's top-left corner at the origin and Y pointing up — where a laser or pen job
//! wants it.
//!
//! Not read (each is a follow-up): CSS class rules (`<style>`), `use` references, fills,
//! gradients and hatch patterns, text, embedded raster images, and a percentage corner radius
//! in a file with no viewport size to refer it to (those corners are drawn square). What the
//! drawing shows of those (all but fills, gradients and patterns) is named in a read note, so
//! it is never left out silently.
//!
//! Elliptical arcs, and any arc under a non-uniform transform, are flattened into line segments.

use std::collections::BTreeMap;

use cadcraft_color::Color;
use cadcraft_doc::{Circle, Common, Drawing, Ellipse, EntityKind, Layer, Line, LwPolyline, Space};
use cadcraft_geom::{Mat3, PolyVertex, Spline, Vec2, Vec3, bulge_to_arc};

use crate::{IoError, Result};

/// A decompressed SVGZ payload larger than this is refused (decompression bomb guard).
const MAX_DECOMPRESSED: usize = 64 << 20;
/// Shape elements per file (rect, circle, path, …; each counted once).
const MAX_ELEMENTS: usize = 500_000;
/// Control points in one spline. A polyline is limited only by [`MAX_TOTAL_VERTS`].
const MAX_CURVE_POINTS: usize = 100_001;
/// Chords per flattened arc.
const MAX_ARC_CHORDS: usize = 10_000;
/// Generated vertices retained across the whole document (all paths and shapes), so repeated
/// arc/curve flattening cannot amplify a compact input into unbounded geometry.
const MAX_TOTAL_VERTS: usize = 8_000_000;

/// Read an SVG document, or a gzip-compressed one (`.svgz`, Inkscape's "Compressed SVG").
pub fn read(bytes: &[u8]) -> Result<Drawing> {
    let unpacked;
    let plain: &[u8] = if bytes.starts_with(&[0x1f, 0x8b]) {
        unpacked =
            craft_svg::svgz::inflate(bytes, MAX_DECOMPRESSED).map_err(|_| IoError::Format("this SVGZ file's gzip stream is damaged".into()))?;
        &unpacked
    } else {
        bytes
    };
    let text = std::str::from_utf8(plain).map_err(|_| IoError::Format("SVG files must be UTF-8".into()))?;
    let mut parser = Parser::new();
    parser.parse(text)?;
    Ok(parser.drawing)
}

fn parse_err<E: std::fmt::Display>(e: E) -> IoError {
    IoError::Format(format!("SVG: {e}"))
}

fn v3(p: Vec2) -> Vec3 {
    Vec3::new(p.x, p.y, 0.0)
}

struct Parser {
    drawing: Drawing,
    /// Root viewBox/unit mapping composed with every open container transform.
    stack: Vec<Mat3>,
    /// Current Inkscape layer name.
    layer: String,
    elements: usize,
    /// Generated vertices still allowed across the whole document. Arc/curve flattening can turn
    /// a compact path into many samples, and each flushed run is retained, so without a shared
    /// budget repeated arcs amplify a small input into gigabytes of geometry (CWE-400).
    verts_left: usize,
    /// What was left out, by kind ([`LeftOut`]).
    left_out: BTreeMap<LeftOut, usize>,
    /// Shapes left out because their coordinates or extents overflow: invalid, not unsupported.
    too_large: usize,
}

/// Drawn content the reader leaves out, named in the drawing's read note.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum LeftOut {
    Text,
    Image,
    Use,
    Style,
    RoundedCorners,
}

impl LeftOut {
    fn describe(self, n: usize) -> String {
        let (one, many) = match self {
            Self::Text => ("text", "texts"),
            Self::Image => ("raster image", "raster images"),
            Self::Use => ("`<use>` copy", "`<use>` copies"),
            Self::Style => ("`<style>` sheet (its class rules aren't applied)", "`<style>` sheets (their class rules aren't applied)"),
            Self::RoundedCorners => (
                "rectangle with a percentage corner radius and no viewport size (drawn square)",
                "rectangles with a percentage corner radius and no viewport size (drawn square)",
            ),
        };
        format!("{n} {}", if n == 1 { one } else { many })
    }
}

impl Parser {
    /// Initialize a metric SVG drawing with one document-wide generated-vertex allowance.
    fn new() -> Self {
        Parser {
            drawing: Drawing::new_metric(),
            stack: vec![Mat3::IDENTITY],
            layer: "0".into(),
            elements: 0,
            verts_left: MAX_TOTAL_VERTS,
            left_out: BTreeMap::new(),
            too_large: 0,
        }
    }

    /// The read notes on what was left out: what isn't read yet, then what is invalid.
    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if !self.left_out.is_empty() {
            let list: Vec<String> = self.left_out.iter().map(|(k, n)| k.describe(*n)).collect();
            notes.push(format!("SVG: CADCraft doesn't read these yet, so they were left out: {}", list.join(", ")));
        }
        match self.too_large {
            0 => {}
            1 => notes.push("SVG: 1 shape was left out as invalid: its coordinates or size are too large to represent".into()),
            n => notes.push(format!("SVG: {n} shapes were left out as invalid: their coordinates or size are too large to represent")),
        }
        notes
    }

    fn parse(&mut self, text: &str) -> Result<()> {
        use craft_svg::neutral_document::{self, Event, Skipped};
        let mut failure = None;
        let mut layer_color = 1u8;
        let result = neutral_document::visit(text, &mut |event| {
            let r = match event {
                Event::Layer(name) => {
                    let color = Color::Index(layer_color);
                    layer_color = if layer_color >= 7 { 1 } else { layer_color + 1 };
                    // The new drawing already has layers of its own (Defpoints): one name, one record.
                    if self.drawing.layer(&name).is_none() {
                        self.drawing.layers.push(Layer { color, ..Layer::new(&name) });
                    }
                    Ok(())
                }
                Event::Shape(shape) => self.map_shape(shape),
            };
            r.map_err(|e| {
                failure = Some(e);
                neutral_document::Error("CAD geometry mapping failed".into())
            })
        });
        if let Some(e) = failure {
            return Err(e);
        }
        let doc = result.map_err(|e| IoError::Format(e.to_string()))?;
        for (kind, count) in doc.skipped {
            let kind = match kind {
                Skipped::Text => LeftOut::Text,
                Skipped::Image => LeftOut::Image,
                Skipped::Use => LeftOut::Use,
                Skipped::Style => LeftOut::Style,
                Skipped::RoundedCorners => LeftOut::RoundedCorners,
            };
            self.left_out.insert(kind, count);
        }
        self.drawing.read_notes.extend(self.notes());
        Ok(())
    }

    fn map_shape(&mut self, shape: craft_svg::neutral_document::Shape) -> Result<()> {
        use craft_svg::neutral_document::Primitive;
        let point = |p: craft_svg::path_data::Point| Vec2::new(p.x, p.y);
        let [a, b, c, d, e, f] = shape.transform;
        if let Some(current) = self.stack.first_mut() {
            *current = Mat3 { a, b, c, d, e, f };
        }
        self.layer = shape.layer;
        match shape.primitive {
            Primitive::Rect { x, y, width, height, rx, ry } if rx > 0.0 && ry > 0.0 => {
                self.emit_subpath(&rounded_rect(x, y, width, height, rx, ry))?;
            }
            Primitive::Rect { x, y, width, height, .. } => {
                let pts = [Vec2::new(x, y), Vec2::new(x + width, y), Vec2::new(x + width, y + height), Vec2::new(x, y + height)];
                self.add_polyline(&pts.map(|p| self.map(p)), true)?;
            }
            Primitive::Circle { center, radius } => self.add_rounded(point(center), radius, radius)?,
            Primitive::Ellipse { center, rx, ry } => self.add_rounded(point(center), rx, ry)?,
            Primitive::Line { a, b } => self.add(EntityKind::Line(Line { a: v3(self.map(point(a))), b: v3(self.map(point(b))) }))?,
            Primitive::Polyline { points, closed } => {
                self.add_polyline(&points.into_iter().map(|p| self.map(point(p))).collect::<Vec<_>>(), closed)?
            }
            Primitive::Path(paths) => {
                for path in paths {
                    let path = Subpath {
                        start: point(path.start),
                        closed: path.closed,
                        ends_on_start: false,
                        segs: path
                            .segs
                            .into_iter()
                            .map(|seg| match seg {
                                craft_svg::path_data::Segment::Line(p) => Seg::Line(point(p)),
                                craft_svg::path_data::Segment::Cubic(a, b, c) => Seg::Cubic(point(a), point(b), point(c)),
                                craft_svg::path_data::Segment::Arc { rx, ry, rot, large, sweep, end } => {
                                    Seg::Arc { rx, ry, rot, large, sweep, end: point(end) }
                                }
                            })
                            .collect(),
                    };
                    self.emit_subpath(&path)?;
                }
            }
        }
        Ok(())
    }

    /// The composed mapping for the current nesting: SVG user units → drawing units (mm).
    fn cur(&self) -> Mat3 {
        *self.stack.last().unwrap_or(&Mat3::IDENTITY)
    }

    fn map(&self, p: Vec2) -> Vec2 {
        self.cur().apply(p)
    }

    fn map_vec(&self, v: Vec2) -> Vec2 {
        self.cur().apply_vec(v)
    }

    /// Charge an entity against element and retained-vertex limits before adding it to model space.
    fn add(&mut self, kind: EntityKind) -> Result<()> {
        self.elements += 1;
        if self.elements > MAX_ELEMENTS {
            return Err(IoError::Format(format!("SVG: more than {MAX_ELEMENTS} elements")));
        }
        // Charge the vertices this entity retains against the shared document budget, so repeated
        // flattened arcs/curves cannot amplify a compact path into unbounded geometry (CWE-400).
        // A shape left out below was generated all the same, so it is charged too.
        let verts = match &kind {
            EntityKind::LwPolyline(p) => p.vertices.len(),
            EntityKind::Spline(s) => s.control.len(),
            _ => 1,
        };
        self.verts_left = self.verts_left.checked_sub(verts).ok_or_else(|| IoError::Format("SVG: too much generated geometry".into()))?;
        // Finite numbers can still overflow through transforms and relative steps (`l1e308 0` twice).
        if !finite(&kind) {
            self.too_large += 1;
            return Ok(());
        }
        let common = Common { layer: self.layer.clone(), ..Common::default() };
        self.drawing.add(&Space::Model, common, kind).map(|_| ()).map_err(parse_err)
    }

    /// A circle or ellipse through a transform. A circle stays a `CIRCLE` under rotations,
    /// uniform scales and reflections; anything else becomes an `ELLIPSE` holding the axes
    /// of the transformed shape — a linear map sends the unit circle to an ellipse whose
    /// semi-axes are the square roots of the eigenvalues of `A·Aᵀ`. With `B = [bx by]` the
    /// ellipse is `center + B·(cos t, sin t)`; `B·Bᵀ` lives in the drawing plane, so its leading
    /// eigenvector is the major axis's direction. `major` is that axis from the centre, as
    /// [`Ellipse::major`] is everywhere else.
    fn add_rounded(&mut self, center_user: Vec2, rx: f64, ry: f64) -> Result<()> {
        let center = self.map(center_user);
        let bx = self.map_vec(Vec2::new(rx, 0.0));
        let by = self.map_vec(Vec2::new(0.0, ry));
        let len = |v: Vec2| v.x.hypot(v.y);
        let (lbx, lby, dot) = (len(bx), len(by), bx.x * by.x + bx.y * by.y);
        if lbx.is_finite() && lby.is_finite() && (lbx - lby).abs() <= 1e-9 * (lbx + lby) && dot.abs() <= 1e-9 * lbx * lby {
            return self.add(EntityKind::Circle(Circle { center: v3(center), radius: lbx }));
        }
        // `B·Bᵀ` (B = [bx by]) lives in the output plane, so its eigenvectors are the axes.
        let xx = bx.x * bx.x + by.x * by.x;
        let yy = bx.y * bx.y + by.y * by.y;
        let xy = bx.x * bx.y + by.x * by.y;
        let trace = xx + yy;
        let disc = (trace * trace - 4.0 * (xx * yy - xy * xy)).max(0.0).sqrt();
        let l_max = 0.5 * (trace + disc);
        let l_min = 0.5 * (trace - disc);
        let s_max = l_max.max(0.0).sqrt();
        if s_max <= f64::EPSILON {
            return Ok(());
        }
        let axis = if xy.abs() <= 1e-12 * trace {
            if yy > xx { Vec2::new(0.0, 1.0) } else { Vec2::new(1.0, 0.0) }
        } else {
            let v = Vec2::new(xy, l_max - xx);
            // |v| ≥ |xy| > 1e-12·trace ≥ 0 here, so the division is never by zero.
            v / len(v)
        };
        let ratio = (l_min.max(0.0).sqrt() / s_max).clamp(1e-9, 1.0);
        let major = axis * s_max;
        self.add(EntityKind::Ellipse(Ellipse { center: v3(center), major: v3(major), ratio, start: 0.0, end: std::f64::consts::TAU }))
    }

    fn add_polyline(&mut self, pts: &[Vec2], closed: bool) -> Result<()> {
        if pts.len() < 2 {
            return Ok(());
        }
        let vertices = pts.iter().map(|p| PolyVertex::new(*p)).collect();
        self.add(EntityKind::LwPolyline(LwPolyline { vertices, closed, const_width: 0.0, elevation: 0.0, plinegen: false }))
    }

    /// Emit one subpath: runs of lines and arcs become an `LWPOLYLINE` (an arc becomes a
    /// bulge vertex, exactly like DXF's polyline bulge), runs of Bézier curves become a
    /// `SPLINE`. Only a circular arc (`rx == ry`) under a uniform transform is a bulge; an
    /// elliptical arc, or any arc under a non-uniform transform, is flattened into line
    /// vertices instead.
    fn emit_subpath(&mut self, sp: &Subpath) -> Result<()> {
        let m = self.cur();
        let det = m.det();
        let ex = m.apply_vec(Vec2::new(1.0, 0.0));
        let ey = m.apply_vec(Vec2::new(0.0, 1.0));
        // Relative to the basis vectors' size, so a tiny but non-uniform scale isn't taken as uniform.
        let mag = ex.x * ex.x + ex.y * ex.y + ey.x * ey.x + ey.y * ey.y;
        let uniform = mag > 0.0
            && (ex.x * ex.x + ex.y * ex.y - (ey.x * ey.x + ey.y * ey.y)).abs() <= 1e-9 * mag
            && (ex.x * ey.x + ex.y * ey.y).abs() <= 1e-9 * mag;
        let scale = det.abs().sqrt();

        let mut run: Vec<PolyVertex> = Vec::new();
        let mut ctrl: Vec<Vec2> = Vec::new();
        let mut has_spline = false;
        let mut cur_user = sp.start;
        let mut cur = m.apply(sp.start);

        for seg in &sp.segs {
            // SVG 1.1 (F.6.2) draws an arc with a zero radius as a straight line to its end point.
            let line;
            let seg = match seg {
                Seg::Arc { rx, ry, end, .. } if *rx == 0.0 || *ry == 0.0 => {
                    line = Seg::Line(*end);
                    &line
                }
                _ => seg,
            };
            match seg {
                Seg::Line(p) => {
                    self.flush_ctrl(&mut ctrl)?;
                    if run.is_empty() {
                        run.push(PolyVertex::new(cur));
                    }
                    cur = m.apply(*p);
                    run.push(PolyVertex::new(cur));
                    cur_user = *p;
                }
                Seg::Cubic(c1, c2, p) => {
                    has_spline = true;
                    self.flush_run(&mut run, false)?;
                    if ctrl.is_empty() {
                        ctrl.push(cur);
                    }
                    ctrl.push(m.apply(*c1));
                    ctrl.push(m.apply(*c2));
                    cur = m.apply(*p);
                    ctrl.push(cur);
                    cur_user = *p;
                    if ctrl.len() > MAX_CURVE_POINTS {
                        return Err(IoError::Format("SVG: one path has too many curve points".into()));
                    }
                }
                Seg::Arc { rx, ry, rot, large, sweep, end } => {
                    if (*end - cur_user).len() <= 0.0 {
                        // Coincident endpoints: the arc is omitted.
                    } else if uniform && scale > 0.0 && (rx - ry).abs() <= 1e-9 * (rx + ry) {
                        let r = rx * scale;
                        let flipped = det < 0.0;
                        if r > 0.0
                            && let Some((_, delta)) = arc_center_circular(cur, m.apply(*end), r, *large, *sweep != flipped)
                        {
                            self.flush_ctrl(&mut ctrl)?;
                            if run.is_empty() {
                                run.push(PolyVertex::new(cur));
                            }
                            if let Some(last) = run.last_mut() {
                                last.bulge = (delta / 4.0).tan();
                            }
                            run.push(PolyVertex::new(m.apply(*end)));
                            cur = m.apply(*end);
                            cur_user = *end;
                        }
                    } else if *rx > 0.0 && *ry > 0.0 {
                        self.flush_ctrl(&mut ctrl)?;
                        if run.is_empty() {
                            run.push(PolyVertex::new(cur));
                        }
                        // The samples join the current run, so a closed path stays one polyline.
                        // The first sample repeats the current point.
                        for p in flatten_arc(&m, cur_user, *end, (*rx, *ry), *rot, *large, *sweep)?.into_iter().skip(1) {
                            run.push(PolyVertex::new(p));
                        }
                        cur = m.apply(*end);
                        cur_user = *end;
                    }
                }
            }
            // Stop a run that the file's vertex budget can no longer take, before it grows further.
            if run.len() > self.verts_left {
                return Err(IoError::Format("SVG: too much generated geometry".into()));
            }
        }
        if sp.closed && has_spline {
            self.flush_ctrl(&mut ctrl)?;
            let start = m.apply(sp.start);
            if cur != start {
                if run.is_empty() {
                    run.push(PolyVertex::new(cur));
                }
                run.push(PolyVertex::new(start));
            }
        }
        if sp.ends_on_start && run.len() > 2 {
            // The last segment's end repeats the first vertex; its bulge is on the vertex before.
            run.pop();
        }
        self.flush_run(&mut run, sp.closed && !has_spline)?;
        self.flush_ctrl(&mut ctrl)?;
        Ok(())
    }

    fn flush_run(&mut self, run: &mut Vec<PolyVertex>, closed: bool) -> Result<()> {
        if run.len() >= 2 {
            let vertices = std::mem::take(run);
            self.add(EntityKind::LwPolyline(LwPolyline { vertices, closed, const_width: 0.0, elevation: 0.0, plinegen: false }))?;
        } else {
            run.clear();
        }
        Ok(())
    }

    fn flush_ctrl(&mut self, ctrl: &mut Vec<Vec2>) -> Result<()> {
        if ctrl.len() >= 4 {
            let mut spline = Spline::from_control(std::mem::take(ctrl), 3);
            // A chain of Béziers, each sharing its first point with the one before it: with every
            // join a knot three times over, the spline is that chain. Single knots would give a
            // smooth curve past the same control points, which is another shape.
            let curves = (spline.control.len() - 1) / 3;
            spline.knots = std::iter::once(0).chain((0..=curves).flat_map(|k| [k; 3])).chain(std::iter::once(curves)).map(|k| k as f64).collect();
            self.add(EntityKind::Spline(spline))?;
        } else {
            ctrl.clear();
        }
        Ok(())
    }
}

/// Every coordinate of an entity the reader makes is finite, and so are its extents: a finite
/// centre and radius can still reach past the largest number.
fn finite(kind: &EntityKind) -> bool {
    match kind {
        EntityKind::Line(l) => l.a.is_finite() && l.b.is_finite(),
        EntityKind::Circle(c) => {
            c.center.is_finite()
                && c.radius.is_finite()
                && cadcraft_geom::Circle::new(c.center.xy(), c.radius).bounds().corners().iter().all(|p| p.is_finite())
        }
        EntityKind::Ellipse(e) => {
            // Half the box is `hypot` of the major axis and the minor axis (`ratio` times it, turned).
            let (m, r) = (e.major.xy(), e.ratio);
            e.center.is_finite() && e.major.is_finite() && e.ratio.is_finite() && box_finite(e.center.xy(), m.x.hypot(r * m.y), m.y.hypot(r * m.x))
        }
        EntityKind::LwPolyline(p) => p.vertices.iter().all(|v| v.p.is_finite() && v.bulge.is_finite()) && bulges_finite(p),
        EntityKind::Spline(s) => s.control.iter().all(|p| p.is_finite()),
        // The SVG reader doesn't make these.
        EntityKind::Point(_)
        | EntityKind::Arc(_)
        | EntityKind::Polyline3d(_)
        | EntityKind::Helix(_)
        | EntityKind::Ray(_)
        | EntityKind::XLine(_)
        | EntityKind::Text(_)
        | EntityKind::MText(_)
        | EntityKind::AttDef(_)
        | EntityKind::Insert(_)
        | EntityKind::Dimension(_)
        | EntityKind::MLine(_)
        | EntityKind::Leader(_)
        | EntityKind::MLeader(_)
        | EntityKind::Hatch(_)
        | EntityKind::Solid(_)
        | EntityKind::Trace(_)
        | EntityKind::Face3d(_)
        | EntityKind::PolyfaceMesh(_)
        | EntityKind::Region(_)
        | EntityKind::Viewport(_)
        | EntityKind::Image(_)
        | EntityKind::Wipeout(_)
        | EntityKind::Table(_)
        | EntityKind::Tolerance(_)
        | EntityKind::Unknown(_) => true,
    }
}

/// The box `centre ± (hx, hy)` is finite.
fn box_finite(c: Vec2, hx: f64, hy: f64) -> bool {
    [c.x - hx, c.x + hx, c.y - hy, c.y + hy].iter().all(|v| v.is_finite())
}

/// Every arc segment of the polyline (a bulge between finite vertices) has a finite centre and
/// radius, and the quadrant points it passes through are finite.
fn bulges_finite(p: &LwPolyline) -> bool {
    let n = p.vertices.len();
    p.vertices.iter().enumerate().all(|(i, v)| {
        let next = if i + 1 < n {
            p.vertices.get(i + 1)
        } else if p.closed {
            p.vertices.first()
        } else {
            None
        };
        let Some((arc, _)) = next.and_then(|w| bulge_to_arc(v.p, w.p, v.bulge)) else { return true };
        arc.center.is_finite()
            && arc.radius.is_finite()
            && (0..4)
                .map(|k| f64::from(k) * std::f64::consts::FRAC_PI_2)
                .all(|a| !arc.contains_angle(a) || Vec2::polar(arc.center, arc.radius, a).is_finite())
    })
}

/// A rounded rectangle as SVG defines it: from the top edge clockwise, each corner an arc of
/// the `rx`×`ry` ellipse. A side whose radii take its whole length has no straight part.
fn rounded_rect(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> Subpath {
    let start = Vec2::new(x + rx, y);
    let corners = [
        (Vec2::new(x + w - rx, y), Vec2::new(x + w, y + ry)),
        (Vec2::new(x + w, y + h - ry), Vec2::new(x + w - rx, y + h)),
        (Vec2::new(x + rx, y + h), Vec2::new(x, y + h - ry)),
        (Vec2::new(x, y + ry), Vec2::new(x + rx, y)),
    ];
    // craft-svg caps each radius at exactly half its side, so equality means no straight part.
    let straight = [rx < w / 2.0, ry < h / 2.0, rx < w / 2.0, ry < h / 2.0];
    let mut segs = Vec::with_capacity(8);
    for ((edge_end, arc_end), straight) in corners.into_iter().zip(straight) {
        if straight {
            segs.push(Seg::Line(edge_end));
        }
        segs.push(Seg::Arc { rx, ry, rot: 0.0, large: false, sweep: true, end: arc_end });
    }
    Subpath { start, segs, closed: true, ends_on_start: true }
}

/// One `M …` run of a `d` attribute.
struct Subpath {
    start: Vec2,
    segs: Vec<Seg>,
    closed: bool,
    /// The last segment ends on `start`, so its end isn't a vertex of its own.
    ends_on_start: bool,
}

enum Seg {
    Line(Vec2),
    Cubic(Vec2, Vec2, Vec2),
    Arc { rx: f64, ry: f64, rot: f64, large: bool, sweep: bool, end: Vec2 },
}

fn arc_center_circular(p0: Vec2, p1: Vec2, r: f64, large: bool, sweep: bool) -> Option<(Vec2, f64)> {
    let point = |p: Vec2| craft_svg::path_data::Point::new(p.x, p.y);
    craft_svg::path_data::arc_center_circular(point(p0), point(p1), r, large, sweep).map(|(p, angle)| (Vec2::new(p.x, p.y), angle))
}

/// Radii too small to span the chord are scaled up so the arc still reaches its end (SVG F.6.6).
fn scale_up_radii(p0: Vec2, p1: Vec2, rx: f64, ry: f64, phi: f64) -> (f64, f64) {
    if rx <= 0.0 || ry <= 0.0 {
        return (rx, ry);
    }
    let (sphi, cphi) = phi.sin_cos();
    let (dx, dy) = ((p0.x - p1.x) / 2.0, (p0.y - p1.y) / 2.0);
    let (x1, y1) = (cphi * dx + sphi * dy, -sphi * dx + cphi * dy);
    let lambda = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        (rx * s, ry * s)
    } else {
        (rx, ry)
    }
}

/// The most the transform lengthens any direction (its largest singular value).
fn max_stretch(m: &Mat3) -> f64 {
    let (ex, ey) = (m.apply_vec(Vec2::new(1.0, 0.0)), m.apply_vec(Vec2::new(0.0, 1.0)));
    // Work on the matrix divided by its largest entry, so tiny entries don't underflow when squared.
    let big = ex.x.abs().max(ex.y.abs()).max(ey.x.abs()).max(ey.y.abs());
    if big == 0.0 || !big.is_finite() {
        return big;
    }
    // Divide rather than multiply by `1.0 / big`: the reciprocal of a subnormal `big` overflows.
    let (ex, ey) = (Vec2::new(ex.x / big, ex.y / big), Vec2::new(ey.x / big, ey.y / big));
    let (a, b, c) = (ex.x * ex.x + ex.y * ex.y, ey.x * ey.x + ey.y * ey.y, ex.x * ey.x + ex.y * ey.y);
    ((a + b) / 2.0 + ((a - b) / 2.0).hypot(c)).sqrt() * big
}

/// Flatten a general elliptical arc (any `rx`/`ry`/rotation) from `p0` to `p1` in user
/// space, then map every sample through `m`.
fn flatten_arc(m: &Mat3, p0: Vec2, p1: Vec2, (rx, ry): (f64, f64), rot_deg: f64, large: bool, sweep: bool) -> Result<Vec<Vec2>> {
    let (rx, ry) = scale_up_radii(p0, p1, rx, ry, rot_deg.to_radians());
    let (c, theta, delta) = elliptical_params(p0, p1, rx, ry, rot_deg.to_radians(), large, sweep)
        .ok_or_else(|| IoError::Format("SVG: elliptical arc cannot be converted".into()))?;
    let axes = Mat3::rotate(rot_deg.to_radians());
    // The chord tolerance is in drawing units, so size the chords by the radius after the transform.
    let rmax = rx.max(ry) * max_stretch(m);
    let tol = 0.05_f64;
    let steps = if rmax > tol {
        let step = 2.0 * (1.0 - (tol / rmax).min(1.0)).acos().max(1e-6);
        ((delta.abs() / step).ceil() as usize).clamp(8, MAX_ARC_CHORDS)
    } else {
        8
    };
    let mut out = Vec::with_capacity(steps + 1);
    for k in 0..=steps {
        let t = theta + delta * (k as f64) / (steps as f64);
        let local = Vec2::new(rx * t.cos(), ry * t.sin());
        out.push(m.apply(c + axes.apply_vec(local)));
    }
    Ok(out)
}

fn elliptical_params(p0: Vec2, p1: Vec2, rx: f64, ry: f64, phi: f64, large: bool, sweep: bool) -> Option<(Vec2, f64, f64)> {
    let point = |p: Vec2| craft_svg::path_data::Point::new(p.x, p.y);
    craft_svg::path_data::elliptical_params(point(p0), point(p1), rx, ry, phi, large, sweep)
        .map(|(p, start, sweep)| (Vec2::new(p.x, p.y), start, sweep))
}

/// Convert shared SVG path segments to CADCraft's geometry types.
#[cfg(test)]
fn parse_path(d: &str) -> Result<Vec<Subpath>> {
    use craft_svg::path_data::{Point, Segment};
    let point = |p: Point| Vec2::new(p.x, p.y);
    let paths = craft_svg::path_data::parse_path(d).map_err(|e| IoError::Format(e.to_string()))?;
    Ok(paths
        .into_iter()
        .map(|sp| Subpath {
            start: point(sp.start),
            closed: sp.closed,
            ends_on_start: false,
            segs: sp
                .segs
                .into_iter()
                .map(|seg| match seg {
                    Segment::Line(p) => Seg::Line(point(p)),
                    Segment::Cubic(c1, c2, p) => Seg::Cubic(point(c1), point(c2), point(p)),
                    Segment::Arc { rx, ry, rot, large, sweep, end } => Seg::Arc { rx, ry, rot, large, sweep, end: point(end) },
                })
                .collect(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_stretch_survives_a_subnormal_scale() {
        // 1.0 / 5e-309 overflows to infinity, which turned the zero columns into NaN.
        for s in [5e-309, 1e-170, 1.0, 1e300] {
            let got = max_stretch(&Mat3::scale(s, s));
            assert!(got.is_finite() && (got - s).abs() <= s * 1e-12, "scale {s} gave {got}");
        }
        assert_eq!(max_stretch(&Mat3::scale(0.0, 0.0)), 0.0);
    }

    fn arc_of(d: &str) -> (bool, bool, Vec2) {
        let subs = parse_path(d).unwrap_or_else(|e| panic!("{d}: {e:?}"));
        match &subs[0].segs[0] {
            Seg::Arc { large, sweep, end, .. } => (*large, *sweep, *end),
            _ => panic!("not an arc"),
        }
    }

    fn mixed_path(d: &str) -> Drawing {
        let mut parser = Parser::new();
        for subpath in parse_path(d).expect("valid path") {
            parser.emit_subpath(&subpath).expect("valid geometry");
        }
        parser.drawing
    }

    fn assert_separate_curves(d: &str, arc: bool) {
        let drawing = mixed_path(d);
        let entities: Vec<_> = drawing.model.iter().map(|e| &e.kind).collect();
        let [EntityKind::Spline(first), EntityKind::LwPolyline(middle), EntityKind::Spline(last)] = entities.as_slice() else {
            panic!("expected two splines separated by a polyline");
        };
        assert_eq!(first.control.len(), 4);
        assert_eq!(last.control.len(), 4);
        assert!((first.control[3] - middle.vertices[0].p).len() < 1e-9);
        assert!((last.control[0] - middle.vertices[1].p).len() < 1e-9);
        assert_eq!(middle.vertices[0].bulge != 0.0, arc);
    }

    #[test]
    fn line_separates_curve_runs() {
        assert_separate_curves("M0 0 C1 1 2 2 3 0 L5 0 C6 1 7 2 8 0", false);
    }

    #[test]
    fn circular_arc_separates_curve_runs() {
        assert_separate_curves("M0 0 C1 1 2 2 3 0 A1 1 0 0 1 5 0 C6 1 7 2 8 0", true);
    }

    #[test]
    fn closed_mixed_path_returns_to_subpath_start() {
        let drawing = mixed_path("M0 0 C1 1 2 2 3 0 L3 5 Z");
        let entities: Vec<_> = drawing.model.iter().map(|e| &e.kind).collect();
        let [EntityKind::Spline(curve), EntityKind::LwPolyline(line)] = entities.as_slice() else {
            panic!("expected a spline and a polyline");
        };
        assert!(!line.closed);
        assert_eq!(line.vertices.len(), 3);
        assert!((line.vertices[0].p - curve.control[3]).len() < 1e-9);
        assert!((line.vertices[2].p - curve.control[0]).len() < 1e-9);
    }

    #[test]
    fn compact_arc_flags_read_as_single_characters() {
        let spaced = arc_of("M10 10 a20 20 0 0 1 20 20");
        assert_eq!(arc_of("M10 10 a20 20 0 01 20 20"), spaced);
        assert_eq!(arc_of("M10 10 a20 20 0 0120 20"), spaced);
        assert_eq!(arc_of("M10 10 a20 20 0 1 0 20 20"), (true, false, spaced.2));
        assert!(arc_of("M10 10 a20 20 0 10-20 20").0);
    }

    #[test]
    fn extents_past_the_largest_number_are_not_finite() {
        let ellipse = |c: Vec2, major: Vec2| EntityKind::Ellipse(Ellipse { center: v3(c), major: v3(major), ratio: 1.0, start: 0.0, end: 0.0 });
        assert!(!finite(&ellipse(Vec2::new(1e308, 0.0), Vec2::new(1e308, 0.0))));
        assert!(finite(&ellipse(Vec2::new(5e307, 0.0), Vec2::new(5e307, 0.0))));
        // Turned, its box is wider than its axis: `centre ± major` is finite, the box isn't.
        assert!(!finite(&ellipse(Vec2::new(6e307, 0.0), Vec2::new(9e307, 9e307))));
        assert!(finite(&ellipse(Vec2::ZERO, Vec2::new(9e307, 9e307))));
        // Half circles between the same finite points: bulging up passes 1.8e308, down doesn't.
        let half = |bulge: f64| {
            let (a, b) = (Vec2::new(0.0, 1.5e308), Vec2::new(1e308, 1.5e308));
            let vertices = vec![PolyVertex::with_bulge(a, bulge), PolyVertex::new(b)];
            EntityKind::LwPolyline(LwPolyline { vertices, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false })
        };
        assert!(!finite(&half(-1.0)));
        assert!(finite(&half(1.0)));
    }
}
