use super::{
    Accept, EntityKind, Input, Interactive, PolyVertex, Prompt, Result, Session, Step, Value, Vec2, added, bad, bool_or, curves, f64_or, lwpoly,
    number, other, point_param, point_req, rect_corners_fit, rect_with_corners, size_param,
};
use crate::cmd::inquiry::fmt_d;
use crate::last_used::RectangModes;

// =====================================================================================
// RECTANG with Area / Dimensions / Rotation / Width / Elevation / Thickness
// =====================================================================================

fn rect_kind(first: Vec2, (w, h): (f64, f64), rot: f64, fillet: f64, chamfer: (f64, f64), width: f64, elevation: f64) -> EntityKind {
    let local = rect_with_corners(Vec2::ZERO, Vec2::new(w, h), fillet, chamfer);
    let vs = local.into_iter().map(|v| PolyVertex { p: first + v.p.rotate(rot), ..v }).collect();
    let mut k = lwpoly(vs, true);
    if let EntityKind::LwPolyline(pl) = &mut k {
        pl.const_width = width.max(0.0);
        pl.elevation = elevation;
    }
    k
}

/// The area a fillet's or chamfer's four corners take off the full rectangle (a fillet wins).
fn corner_area(fillet: f64, chamfer: (f64, f64)) -> f64 {
    if fillet > 0.0 {
        (4.0 - std::f64::consts::PI) * fillet * fillet
    } else if chamfer.0 > 0.0 && chamfer.1 > 0.0 {
        2.0 * chamfer.0 * chamfer.1
    } else {
        0.0
    }
}

/// The sides of the rectangle of `area` with one side `side`, its length (or with `breadth`,
/// its width). AutoCAD sizes it so that the outline, corners cut, encloses the area: the corners'
/// area is added back. When the corners then don't fit they stay square, and the area is the full
/// rectangle's.
fn area_sides(area: f64, side: f64, breadth: bool, fillet: f64, chamfer: (f64, f64)) -> (f64, f64) {
    let sides = |a: f64| if breadth { (a / side, side) } else { (side, a / side) };
    let (w, h) = sides(area + corner_area(fillet, chamfer));
    if rect_corners_fit(Vec2::new(w, h), fillet, chamfer) { (w, h) } else { sides(area) }
}

/// The width and height of a rectangle from its `dimensions`, its `p2` corner, its `area` with
/// `length` or `breadth`, or its second corner `p2`, rotated by `rot` about `a`.
fn rect_size(p: &Value, a: Vec2, rot: f64, centered: bool, fillet: f64, chamfer: (f64, f64)) -> Result<(f64, f64)> {
    Ok(if let Some(d) = p.get("dimensions").and_then(Value::as_array) {
        let l = d.first().and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| bad("rectang", "dimensions: [length, width]"))?;
        let wd = d.get(1).and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| bad("rectang", "dimensions: [length, width]"))?;
        let (sx, sy) = match point_param(p, "p2") {
            Some(q) => {
                let loc = (q - a).rotate(-rot);
                (if loc.x < 0.0 { -1.0 } else { 1.0 }, if loc.y < 0.0 { -1.0 } else { 1.0 })
            }
            None => (1.0, 1.0),
        };
        (l.abs() * sx, wd.abs() * sy)
    } else if let Some(area) = p.get("area").and_then(Value::as_f64).filter(|v| v.is_finite()) {
        if area <= 0.0 {
            return Err(bad("rectang", "area must be positive"));
        }
        match (p.get("length").and_then(Value::as_f64), p.get("breadth").and_then(Value::as_f64)) {
            (Some(l), _) if l.is_finite() && l > 0.0 => area_sides(area, l, false, fillet, chamfer),
            (_, Some(b)) if b.is_finite() && b > 0.0 => area_sides(area, b, true, fillet, chamfer),
            _ => return Err(bad("rectang", "area needs `length` or `breadth`")),
        }
    } else {
        let b = point_req("rectang", p, "p2")?;
        let loc = (b - a).rotate(-rot);
        // In centre mode the picked point is one corner, mirrored across the centre.
        if centered { (2.0 * loc.x, 2.0 * loc.y) } else { (loc.x, loc.y) }
    })
}

/// Draws a rectangle from the JSON form: `p1` is a corner, or the centre when `center` is
/// true, and the size comes from `p2`, `dimensions` or `area` plus `length`/`breadth`.
pub(crate) fn run_rectang2(s: &mut Session, p: &Value) -> Result<Value> {
    const KEYS: [&str; 13] =
        ["p1", "p2", "center", "dimensions", "area", "length", "breadth", "rotation", "fillet", "chamfer", "width", "elevation", "thickness"];
    // A misspelt option would otherwise be dropped and the rectangle drawn without it.
    if let Some(obj) = p.as_object()
        && let Some(k) = obj.keys().find(|k| !KEYS.contains(&k.as_str()))
    {
        return Err(bad("rectang", format!("unknown parameter `{k}`; the parameters are {}", KEYS.join(", "))));
    }
    let a = point_req("rectang", p, "p1")?;
    // Centre mode: `p1` is the rectangle's centre, so the rectangle spans it evenly.
    let centered = bool_or(p, "center", false);
    let rot = f64_or(p, "rotation", 0.0).to_radians();
    let ch = p
        .get("chamfer")
        .and_then(Value::as_array)
        .map(|c| (c.first().and_then(Value::as_f64).unwrap_or(0.0), c.get(1).and_then(Value::as_f64).unwrap_or(0.0)))
        .map(|(x, y)| (if x.is_finite() { x } else { 0.0 }, if y.is_finite() { y } else { 0.0 }))
        .unwrap_or((0.0, 0.0));
    if ch.0 < 0.0 || ch.1 < 0.0 {
        return Err(bad("rectang", "`chamfer` distances must be zero or positive"));
    }
    let fillet = size_param("rectang", p, "fillet", true)?.unwrap_or(0.0);
    let width = size_param("rectang", p, "width", true)?.unwrap_or(0.0);
    let (w, h) = rect_size(p, a, rot, centered, fillet, ch)?;
    if w.abs() < 1e-12 || h.abs() < 1e-12 || !w.is_finite() || !h.is_finite() {
        return Err(bad("rectang", "rectangle has no area"));
    }
    let first = if centered { a - Vec2::new(w / 2.0, h / 2.0).rotate(rot) } else { a };
    let k = rect_kind(first, (w, h), rot, fillet, ch, width, f64_or(p, "elevation", 0.0));
    let hd = s.add_entity(k)?;
    // A rectangle has its own thickness option and does not take THICKNESS.
    let th = f64_or(p, "thickness", 0.0);
    s.doc_mut()?.modify_entity(hd, |e| e.common.thickness = th)?;
    added(hd)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum RAsk {
    Chamfer1,
    Chamfer2,
    Fillet,
    Width,
    Elevation,
    Thickness,
    Area,
    AreaBasis,
    AreaLength,
    AreaWidth,
    DimL,
    DimW,
    Rotation,
    RotPick1,
    RotPick2(Vec2),
}

#[derive(Default)]
pub(crate) struct RectM2 {
    first: Option<Vec2>,
    /// The Z of the first point ([`Session::point_z`]), and that of a point given without one
    /// ([`Session::plane_z`]). Unless they are the same, this rectangle lies at the first rather
    /// than at `elevation` above the second, which stays as set for the next one.
    first_z: f64,
    plane_z: f64,
    /// The first point is the rectangle's centre (the `Center` option), not a corner.
    center: bool,
    fillet: f64,
    chamfer: (f64, f64),
    width: f64,
    elevation: f64,
    thickness: f64,
    /// From the X axis of the current UCS.
    rotation: f64,
    dims: Option<(f64, f64)>,
    area: f64,
    asking: Option<RAsk>,
}

/// The rotation two picked points show, from the UCS X axis: none along it, or when they are the
/// same point.
fn picked_rotation(s: &Session, from: Vec2, to: Vec2) -> f64 {
    let rotation = from.angle_to(to) - s.input_ucs().rotation();
    if from.near(to, 1e-12) || rotation.abs() < 1e-12 { 0.0 } else { rotation }
}

/// A rectangle's rotation (radians counterclockwise from the UCS X axis) as AutoCAD 2024 shows it: from
/// ANGBASE in the ANGDIR sense, in the drawing's angle units, to two places. Rotation 30 typed
/// with ANGBASE 90 and ANGDIR 1 shows as "120.00", and 30.5 in degrees/minutes/seconds as
/// "30d30'".
fn rotation_text(s: &Session, rotation: f64) -> String {
    let au = s.angle_settings();
    crate::units::format_angle(au.shown(rotation + s.input_ucs().rotation()), au.aunits, 2)
}

/// AutoCAD 2024's line listing the RECTANG modes that are set, `None` when none is ("Current
/// rectangle modes:  Chamfer=2.2518 x 3.7663  Rotation=50.50"): distances in the drawing's
/// units, the rotation as [`rotation_text`] shows it.
fn modes_line(s: &Session, m: &RectangModes) -> Option<String> {
    let (u, p) = s.try_doc().map(|d| (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4))).unwrap_or((2, 4));
    let d = |v: f64| crate::units::format_distance(v, u, p);
    let mut parts = Vec::new();
    if m.chamfer.0 > 0.0 || m.chamfer.1 > 0.0 {
        parts.push(format!("Chamfer={} x {}", d(m.chamfer.0), d(m.chamfer.1)));
    }
    if m.fillet > 0.0 {
        parts.push(format!("Fillet={}", d(m.fillet)));
    }
    if m.elevation != 0.0 {
        parts.push(format!("Elevation={}", d(m.elevation)));
    }
    if m.thickness != 0.0 {
        parts.push(format!("Thickness={}", d(m.thickness)));
    }
    if m.width > 0.0 {
        parts.push(format!("Width={}", d(m.width)));
    }
    // Listed when the rectangle is turned from +X at all, to two places, whatever ANGBASE says.
    let turned = format!("{:.2}", m.rotation.to_degrees().rem_euclid(360.0));
    if turned != "0.00" && turned != "360.00" {
        parts.push(format!("Rotation={}", rotation_text(s, m.rotation)));
    }
    (!parts.is_empty()).then(|| format!("Current rectangle modes:  {}", parts.join("  ")))
}

impl RectM2 {
    /// The modes the next rectangle starts from.
    fn modes(&self) -> RectangModes {
        RectangModes {
            chamfer: self.chamfer,
            fillet: self.fillet,
            width: self.width,
            elevation: self.elevation,
            thickness: self.thickness,
            rotation: self.rotation,
        }
    }
    /// The direction of its length: the UCS X axis turned by its rotation.
    fn direction(&self, s: &Session) -> f64 {
        self.rotation + s.input_ucs().rotation()
    }
    /// Adds the rectangle of full size `w` × `h` with the collected options, drawing it from
    /// the centre when centre mode is on, then applies the requested thickness.
    fn make(&self, s: &mut Session, w: f64, h: f64) -> Result<Step> {
        let Some(a) = self.first else { return Ok(Step::Cancel) };
        s.last_used.rectang = self.modes();
        if w.abs() < 1e-12 || h.abs() < 1e-12 {
            return Err(other("The rectangle has no area."));
        }
        let dir = self.direction(s);
        let first = self.origin(w, h, dir).unwrap_or(a);
        let elevation = if self.first_z == self.plane_z { self.plane_z + self.elevation } else { self.first_z };
        let hd = s.add_entity(rect_kind(first, (w, h), dir, self.fillet, self.chamfer, self.width, elevation))?;
        // A rectangle has its own thickness option and does not take THICKNESS.
        let t = self.thickness;
        s.doc_mut()?.modify_entity(hd, |e| e.common.thickness = t)?;
        Ok(Step::Done)
    }
    /// The rectangle's local origin (the corner `rect_kind` draws from) for a size: the first
    /// point itself as a corner, or the first point less half the size around the centre.
    fn origin(&self, w: f64, h: f64, dir: f64) -> Option<Vec2> {
        let a = self.first?;
        Some(if self.center { a - Vec2::new(w / 2.0, h / 2.0).rotate(dir) } else { a })
    }
    /// The rectangle's signed full size implied by the picked point `p`: explicit `dims` only
    /// take their quadrant from `p`, otherwise `p` is a corner, doubled about the centre in
    /// centre mode.
    fn other_corner(&self, p: Vec2, dir: f64) -> Option<(f64, f64)> {
        let a = self.first?;
        let loc = (p - a).rotate(-dir);
        Some(match self.dims {
            Some((l, w)) => (if loc.x < 0.0 { -l } else { l }, if loc.y < 0.0 { -w } else { w }),
            None => self.free_size(p, dir)?,
        })
    }
    /// The signed full size with `p` as the other corner, ignoring any `dims`.
    fn free_size(&self, p: Vec2, dir: f64) -> Option<(f64, f64)> {
        let loc = (p - self.first?).rotate(-dir);
        // In centre mode the picked point is one corner, mirrored across the centre.
        Some(if self.center { (2.0 * loc.x, 2.0 * loc.y) } else { (loc.x, loc.y) })
    }
    /// The size the rubber band shows for the cursor at `c`: the other corner, or while the
    /// Dimensions option asks for the length, the cursor's size, and while it asks for the
    /// width, the length just entered with the cursor's width.
    fn preview_size(&self, c: Vec2, dir: f64) -> Option<(f64, f64)> {
        match self.asking {
            None => self.other_corner(c, dir),
            Some(RAsk::DimL) => self.free_size(c, dir),
            Some(RAsk::DimW) => Some((self.other_corner(c, dir)?.0, self.free_size(c, dir)?.1)),
            Some(_) => None,
        }
    }
}

impl Interactive for RectM2 {
    fn name(&self) -> &'static str {
        "RECTANG"
    }
    /// Starts from the modes the last rectangle left, and lists the ones that are set.
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let m = s.last_used.rectang;
        self.chamfer = m.chamfer;
        self.fillet = m.fillet;
        self.width = m.width;
        self.elevation = m.elevation;
        self.thickness = m.thickness;
        self.rotation = m.rotation;
        if let Some(line) = modes_line(s, &m) {
            s.echo(line);
        }
        Ok(Step::Continue)
    }
    /// Asks for the pending option's value, or for the first and second points; in centre mode
    /// the first prompt asks for the centre instead of a corner.
    fn prompt(&self, s: &Session) -> Prompt {
        let num = |m: &str, d: f64| Prompt::new(m, Accept::NUMBER).default(fmt_d(s, d));
        if let Some(a) = self.asking {
            return match a {
                RAsk::Chamfer1 => num("Specify first chamfer distance for rectangles", self.chamfer.0),
                RAsk::Chamfer2 => num("Specify second chamfer distance for rectangles", self.chamfer.1),
                RAsk::Fillet => num("Specify fillet radius for rectangles", self.fillet),
                RAsk::Width => num("Specify line width for rectangles", self.width),
                RAsk::Elevation => num("Specify the elevation for rectangles", self.elevation),
                RAsk::Thickness => num("Specify thickness for rectangles", self.thickness),
                // An area, not a length: a plain number in any units.
                RAsk::Area => {
                    let area = if self.area > 0.0 { self.area } else { 100.0 };
                    Prompt::new("Enter area of rectangle in current units", Accept::NUMBER).default(format!("{area:.4}"))
                }
                RAsk::AreaBasis => Prompt::new("Calculate rectangle dimensions based on", curves::KW).kw(&["Length", "Width"]).default("Length"),
                RAsk::AreaLength => num("Enter rectangle length", 10.0),
                RAsk::AreaWidth => num("Enter rectangle width", 10.0),
                RAsk::DimL => num("Specify length for rectangles", self.dims.map(|d| d.0).unwrap_or(10.0)),
                RAsk::DimW => num("Specify width for rectangles", self.dims.map(|d| d.1).unwrap_or(10.0)),
                RAsk::Rotation => Prompt::new("Specify rotation angle", Accept::POINT_OR_NUMBER)
                    .kw(&["Pick points"])
                    .default(rotation_text(s, self.rotation))
                    .base_opt(self.first),
                RAsk::RotPick1 => Prompt::new("Specify first point", Accept::POINT),
                RAsk::RotPick2(b) => Prompt::new("Specify second point", Accept::POINT).base(b),
            };
        }
        match self.first {
            None => {
                let msg = if self.center { "Specify center point for rectangle" } else { "Specify first corner point" };
                Prompt::new(msg, Accept::POINT).kw(&["Chamfer", "CEnter", "Elevation", "Fillet", "Thickness", "Width"])
            }
            Some(p) => Prompt::new("Specify other corner point", Accept::POINT).kw(&["Area", "Dimensions", "Rotation"]).corner(p).xy(),
        }
    }
    /// Consumes one input: option keywords (`Center` only switches the first point's meaning
    /// to the centre and asks nothing), option values, and the points that size the rectangle.
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Some(a) = self.asking {
            let val = |i: &Input, default: f64| -> Result<f64> {
                match i {
                    Input::Text(t) => number(t).ok_or_else(|| other("Requires a number.")),
                    Input::Enter => Ok(default),
                    _ => Err(other("Requires a number.")),
                }
            };
            self.asking = None;
            match a {
                RAsk::Chamfer1 => {
                    self.chamfer.0 = val(&i, self.chamfer.0)?.max(0.0);
                    self.chamfer.1 = self.chamfer.0;
                    self.asking = Some(RAsk::Chamfer2);
                }
                RAsk::Chamfer2 => {
                    self.chamfer.1 = val(&i, self.chamfer.1)?.max(0.0);
                    self.fillet = 0.0;
                }
                RAsk::Fillet => {
                    self.fillet = val(&i, self.fillet)?.max(0.0);
                    self.chamfer = (0.0, 0.0);
                }
                RAsk::Width => self.width = val(&i, self.width)?.max(0.0),
                RAsk::Elevation => self.elevation = val(&i, self.elevation)?,
                RAsk::Thickness => self.thickness = val(&i, self.thickness)?,
                RAsk::Area => {
                    let v = val(&i, if self.area > 0.0 { self.area } else { 100.0 })?;
                    if v <= 0.0 {
                        self.asking = Some(RAsk::Area);
                        return Err(other("Value must be positive."));
                    }
                    self.area = v;
                    self.asking = Some(RAsk::AreaBasis);
                }
                RAsk::AreaBasis => {
                    let w = matches!(&i, Input::Keyword(k) | Input::Text(k) if k.to_ascii_lowercase().starts_with('w'));
                    self.asking = Some(if w { RAsk::AreaWidth } else { RAsk::AreaLength });
                }
                RAsk::AreaLength | RAsk::AreaWidth => {
                    let v = val(&i, 10.0)?;
                    if v <= 0.0 {
                        self.asking = Some(a);
                        return Err(other("Value must be positive."));
                    }
                    let (w, h) = area_sides(self.area, v, a == RAsk::AreaWidth, self.fillet, self.chamfer);
                    return self.make(s, w, h);
                }
                RAsk::DimL => {
                    let l = val(&i, self.dims.map(|d| d.0).unwrap_or(10.0))?.abs();
                    self.dims = Some((l, self.dims.map(|d| d.1).unwrap_or(10.0)));
                    self.asking = Some(RAsk::DimW);
                }
                RAsk::DimW => {
                    let w = val(&i, self.dims.map(|d| d.1).unwrap_or(10.0))?.abs();
                    self.dims = Some((self.dims.map(|d| d.0).unwrap_or(10.0), w));
                }
                RAsk::Rotation => match i {
                    Input::Keyword(_) => self.asking = Some(RAsk::RotPick1),
                    Input::Point(p) => self.rotation = self.first.map_or(0.0, |f| picked_rotation(s, f, p)),
                    // An amount turned in the ANGDIR sense from +X, ANGBASE aside, as AutoCAD takes it.
                    Input::Text(t) => self.rotation = s.angle_settings().rotation(&t).ok_or_else(|| other("Requires a valid angle."))?,
                    _ => {}
                },
                RAsk::RotPick1 => {
                    if let Input::Point(p) = i {
                        self.asking = Some(RAsk::RotPick2(p));
                    }
                }
                RAsk::RotPick2(b) => {
                    if let Input::Point(p) = i {
                        self.rotation = picked_rotation(s, b, p);
                    }
                }
            }
            // A mode is kept as soon as it is set, even if no rectangle follows.
            s.last_used.rectang = self.modes();
            return Ok(Step::Continue);
        }
        match i {
            Input::Keyword(k) => {
                // `Center` only switches the first point's meaning; it asks nothing.
                if k == "CEnter" {
                    self.center = true;
                    return Ok(Step::Continue);
                }
                self.asking = Some(match k.as_str() {
                    "Chamfer" => RAsk::Chamfer1,
                    "Elevation" => RAsk::Elevation,
                    "Fillet" => RAsk::Fillet,
                    "Thickness" => RAsk::Thickness,
                    "Width" => RAsk::Width,
                    "Area" => RAsk::Area,
                    "Dimensions" => RAsk::DimL,
                    _ => RAsk::Rotation,
                });
                Ok(Step::Continue)
            }
            Input::Point(p) => match self.first {
                None => {
                    self.first = Some(p);
                    (self.first_z, self.plane_z) = (s.point_z(), s.plane_z());
                    Ok(Step::Continue)
                }
                Some(_) => {
                    let (w, h) = self.other_corner(p, self.direction(s)).ok_or_else(|| other("No first corner."))?;
                    self.make(s, w, h)
                }
            },
            Input::Enter => Ok(Step::Cancel),
            _ => Ok(Step::Continue),
        }
    }
    /// The rubber-band rectangle for the cursor at `c`, mapped through the same size-and-origin
    /// rules as the committed entity so centre mode previews where it will land. It stays on
    /// screen while the Dimensions option asks for the length and width.
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        let dir = self.direction(s);
        match self.preview_size(c, dir).and_then(|(w, h)| self.origin(w, h, dir).map(|a| (a, w, h))) {
            Some((a, w, h)) if w.abs() > 1e-12 && h.abs() > 1e-12 => {
                vec![rect_kind(a, (w, h), dir, self.fillet, self.chamfer, self.width, self.elevation)]
            }
            _ => Vec::new(),
        }
    }
}
