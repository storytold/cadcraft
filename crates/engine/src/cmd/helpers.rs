//! Shared geometry helpers for commands.

use cadcraft_doc::{Drawing, EntityKind, Handle, Line};
use cadcraft_geom::{PolyVertex, Vec2, Vec3};

/// How high `h` is in the draw order of its space.
pub fn place(d: &Drawing, h: Handle) -> Option<(usize, usize)> {
    d.space(&d.space_of(h)?)?.place(h)
}

/// `hs` from the bottom of the draw order up, for a command that adds objects made from them one
/// by one: added in the order they were selected, a hatch could cover the text that is over it.
pub fn in_draw_order(d: &Drawing, hs: &[Handle]) -> Vec<Handle> {
    let mut out = hs.to_vec();
    out.sort_by_cached_key(|h| place(d, *h));
    out
}

pub fn v3(p: Vec2) -> Vec3 {
    p.to3(0.0)
}

pub fn line(a: Vec2, b: Vec2) -> EntityKind {
    EntityKind::Line(Line { a: v3(a), b: v3(b) })
}

pub fn circle(c: Vec2, r: f64) -> EntityKind {
    EntityKind::Circle(cadcraft_doc::Circle { center: v3(c), radius: r.abs() })
}

/// A circle, arc or text, drawn at z = 0, moved to height `z`. Other objects are left alone.
pub fn raised(mut k: EntityKind, z: f64) -> EntityKind {
    match &mut k {
        EntityKind::Circle(c) => c.center.z = z,
        EntityKind::Arc(a) => a.center.z = z,
        EntityKind::Text(t) => {
            t.insert.z = z;
            if let Some(p) = &mut t.align_pt {
                p.z = z;
            }
        }
        _ => {}
    }
    k
}

pub fn arc(a: &cadcraft_geom::Arc) -> EntityKind {
    arc_at(a, 0.0)
}

/// The arc `a` at height `z`.
pub fn arc_at(a: &cadcraft_geom::Arc, z: f64) -> EntityKind {
    EntityKind::Arc(cadcraft_doc::Arc { center: a.center.to3(z), radius: a.radius, start: a.start, end: a.end })
}

pub fn lwpoly(vs: Vec<PolyVertex>, closed: bool) -> EntityKind {
    EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices: vs, closed, const_width: 0.0, elevation: 0.0, plinegen: false })
}

pub fn rect_vertices(a: Vec2, b: Vec2) -> Vec<PolyVertex> {
    [a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y)].into_iter().map(PolyVertex::new).collect()
}

/// Regular polygon vertices: inscribed (vertex at `radius`) or circumscribed (edge midpoint at `radius`).
pub fn polygon_vertices(center: Vec2, sides: usize, radius_pt: Vec2, inscribed: bool) -> Vec<PolyVertex> {
    let n = sides.clamp(3, 1024);
    let d = radius_pt - center;
    let r = d.len();
    let a0 = d.angle();
    let step = cadcraft_geom::TAU / n as f64;
    // Circumscribed: the picked point is an edge's midpoint and the first vertex is the end of
    // that edge counter-clockwise from it, as AutoCAD 2024 numbers them.
    let (r, a0) = if inscribed { (r, a0) } else { (r / (step / 2.0).cos(), a0 + step / 2.0) };
    (0..n).map(|i| PolyVertex::new(Vec2::polar(center, r, a0 + step * i as f64))).collect()
}

/// The radius point for a polygon whose radius is typed: the bottom edge is horizontal in both
/// modes (inscribed: a vertex half a side's angle past straight down; circumscribed: the bottom
/// edge's midpoint straight down).
pub fn polygon_typed_radius_point(center: Vec2, sides: usize, radius: f64, inscribed: bool) -> Vec2 {
    let down = -std::f64::consts::FRAC_PI_2;
    let a = if inscribed { down + std::f64::consts::PI / sides.clamp(3, 1024) as f64 } else { down };
    Vec2::polar(center, radius, a)
}

/// Polygon from an edge (first two vertices).
pub fn polygon_from_edge(p1: Vec2, p2: Vec2, sides: usize) -> Vec<PolyVertex> {
    let n = sides.clamp(3, 1024);
    let step = cadcraft_geom::TAU / n as f64;
    let mut pts = vec![p1, p2];
    let len = p1.dist(p2);
    let mut ang = p1.angle_to(p2);
    for _ in 2..n {
        ang += step;
        let last = pts.last().copied().unwrap_or(p2);
        pts.push(Vec2::polar(last, len, ang));
    }
    pts.into_iter().map(PolyVertex::new).collect()
}

/// Rectangle vertices from corner `a` to the opposite corner `b`, with a fillet radius or
/// chamfer distances at every corner, in AutoCAD 2024's order: from `a` along X to `b`'s X, then
/// `b`, then back along Y. A chamfer cuts the edge into each corner by its first distance and the
/// edge out of it by its second; each fillet arc starts on the edge into its corner. A fillet or
/// chamfer too large for the shorter side leaves the corners square, each as two coincident
/// vertices, as AutoCAD stores them.
pub fn rect_with_corners(a: Vec2, b: Vec2, fillet: f64, chamfer: (f64, f64)) -> Vec<PolyVertex> {
    let corners = [a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y)];
    let Some((d_in, d_out)) = rect_corner_cuts(fillet, chamfer) else { return corners.into_iter().map(PolyVertex::new).collect() };
    let fits = rect_corners_fit(b - a, fillet, chamfer);
    // Counter-clockwise round the corners (a positive bulge) when `b` is up and right of `a`, or
    // down and left.
    let sign = if (b.x - a.x) * (b.y - a.y) >= 0.0 { 1.0 } else { -1.0 };
    let bulge = if fillet > 0.0 { sign * cadcraft_geom::arc_to_bulge(std::f64::consts::FRAC_PI_2) } else { 0.0 };
    let mut out = Vec::with_capacity(8);
    for (i, cur) in corners.iter().enumerate() {
        let (Some(prev), Some(next)) = (corners.get((i + 3) % 4), corners.get((i + 1) % 4)) else { continue };
        if fits {
            out.push(PolyVertex::with_bulge(*cur + (*prev - *cur).normalized() * d_in, bulge));
            out.push(PolyVertex::new(*cur + (*next - *cur).normalized() * d_out));
        } else {
            out.extend([PolyVertex::new(*cur), PolyVertex::new(*cur)]);
        }
    }
    out
}

/// How far a rectangle's fillet or chamfer cuts into the edges into and out of each corner, if
/// one is set: the fillet radius on both, or the two chamfer distances. A fillet wins over a
/// chamfer.
fn rect_corner_cuts(fillet: f64, chamfer: (f64, f64)) -> Option<(f64, f64)> {
    if fillet > 0.0 {
        Some((fillet, fillet))
    } else if chamfer.0 > 0.0 && chamfer.1 > 0.0 {
        Some(chamfer)
    } else {
        None
    }
}

/// Whether a fillet or chamfer fits a rectangle of `size` (signed sides): its two cuts together
/// no longer than the shorter side. True when neither is set.
pub fn rect_corners_fit(size: Vec2, fillet: f64, chamfer: (f64, f64)) -> bool {
    rect_corner_cuts(fillet, chamfer).is_none_or(|(d_in, d_out)| d_in + d_out <= size.x.abs().min(size.y.abs()) + 1e-12)
}

// ---------- the user's support files ----------

/// Largest support file (linetype, hatch pattern or alias file) read.
pub const MAX_SUPPORT_FILE_BYTES: u64 = 8 << 20;

/// The text of a support file the user gives: a path in `{path_key}` (read from disk; the web has
/// no file system) or the contents in `{text_key}`. Returns the text and a name for messages, or
/// `None` when neither is given. Files over [`MAX_SUPPORT_FILE_BYTES`] are refused; bytes that
/// aren't UTF-8 are read as replacement characters.
pub fn support_text(cmd: &str, p: &serde_json::Value, path_key: &str, text_key: &str) -> crate::Result<Option<(String, String)>> {
    if let Some(text) = p.get(text_key).and_then(serde_json::Value::as_str) {
        if text.len() as u64 > MAX_SUPPORT_FILE_BYTES {
            return Err(super::bad(cmd, format!("`{text_key}` is larger than {} MB", MAX_SUPPORT_FILE_BYTES >> 20)));
        }
        return Ok(Some((text.to_string(), "the given text".into())));
    }
    match p.get(path_key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(path)) => Ok(Some((read_support_file(cmd, path)?, path.clone()))),
        Some(_) => Err(super::bad(cmd, format!("`{path_key}` must be a file path"))),
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// The text of the support file at `path`, once the automation roots allow reading it, up to the size limit.
fn read_support_file(cmd: &str, path: &str) -> crate::Result<String> {
    crate::file_access::check_read(path).map_err(|e| super::bad(cmd, e))?;
    // `read_capped` opens without blocking and refuses anything but a regular file, so a FIFO cannot hang the thread.
    let bytes = crate::capped_read::read_capped(std::path::Path::new(path), MAX_SUPPORT_FILE_BYTES as usize).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidData {
            super::bad(cmd, format!("{path}: larger than {} MB", MAX_SUPPORT_FILE_BYTES >> 20))
        } else {
            super::bad(cmd, format!("{path}: {e}"))
        }
    })?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The text of a support file (a linetype or hatch pattern file, say), size-limited and held to the automation roots.
#[cfg(target_arch = "wasm32")]
fn read_support_file(cmd: &str, _path: &str) -> crate::Result<String> {
    Err(super::bad(cmd, "paths are not available on the web; pass the file's contents"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A support-file path naming a FIFO is refused at once instead of blocking on open.
    #[test]
    fn support_file_fifo_is_refused_without_blocking() {
        let dir = std::env::temp_dir().join(format!("cadcraft-support-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("pat.pat");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let err = read_support_file("hatch", fifo.to_str().unwrap()).unwrap_err();
        assert!(err.to_string().contains("not a regular file"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
