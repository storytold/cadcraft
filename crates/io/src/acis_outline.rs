//! The outline of a REGION read from DWG or DXF, from its ACIS data, for display (#2174).
//!
//! A foreign REGION is kept as an unknown object whose groups are its own (`Unknown::tags`), and
//! saving writes them back unchanged. This module only reads those groups: it finds the planar
//! face of a region whose edges are lines and elliptical arcs (circles included), and returns its
//! loops, flattened to polylines in plan view (the XY plane). A region it cannot read exactly
//! (another surface, a spline or other edge, an edge reversed against its curve, a vertical
//! face, another ACIS version, bad or oversized data) gives `None`, and it stays undrawn as before.
//!
//! The face is in the coordinates of its body, which the body's transform places in the drawing.
//! This module does not read a transform: a body with one (its last field, after the lump and the
//! wire, is a pointer and not `$-1`) is left undrawn, so a placed region is never drawn where it
//! is not. The last field of the body in all ten regions of the file named below is `$-1`.
//!
//! Sources, all public:
//! - Spatial's ACIS 7.0 SAT save file format (chapter 2 of the SAT format document, published at
//!   paulbourke.net/dataformats/sat/): a three-line header, records of an identifier and data
//!   ended by `#`, `$n` pointers with `$-1` for null, `@n` counted strings, `forward` and
//!   `reversed` senses, and the interval tokens `I` (infinite) and `F` (finite bound).
//! - ezdxf's documentation of its ACIS support (MIT): the topology body, lump, shell, face, loop,
//!   coedge, edge and vertex, and the plane, straight and ellipse curves.
//! - The record layouts for ACIS version 20800 were worked out from the `a4jp - 3d screw - test.dwg`
//!   file attached to #2174 (not in the repository) and checked on two of its ten regions: every
//!   edge's end vertices lie on its curve at the edge's parameters, and each loop's coedges join
//!   end to end.
//!   Each record is: identifier, attribute pointer, ID (-1), history pointer, then its data. The
//!   tests use synthetic text only.
//!
//! Pre-2013 DXF and DWG store SAT text in group 1 lines, each character `c` but a space as
//! `159 - c`. Checked on the `a4jp - 3d screw - test.dwg` file attached to #2174: decoding its
//! group 1 text gives the version 20800 header and the records. The file has no group 3, so the
//! joining of group 3 is not checked. The ACIS data of 2013 and later is binary (SAB) in the data
//! store: not read here.

use cadcraft_doc::{HatchLoop, MAX_REGION_LOOPS};
use cadcraft_geom::{PolyVertex, Vec2};

/// The one SAT version whose record layouts are read here.
const VERSION: f64 = 20800.0;
/// Most characters of SAT text read.
const MAX_CHARS: usize = 8 << 20;
/// Most records read in one region.
const MAX_RECORDS: usize = 200_000;
/// Most points in one region's loops.
const MAX_POINTS: usize = 200_000;
/// A bound on the segments one elliptical edge is flattened into. An edge sweeps at most one turn
/// (about 33 segments at eight a quarter turn), so this is a guard that is not reached.
const MAX_SEGMENTS: usize = 1024;
/// Most values in one record: a loop, coedge, edge or vertex has a few, so a longer record is not one
/// this module reads (spline data can be longer; a region with such a record stays undrawn).
const MAX_TOKENS: usize = 4096;
/// Most faces in a region: one planar sheet.
const MAX_FACES: usize = 1;
/// Largest distance, in drawing units, at which two points are the same.
const TOL: f64 = 1e-4;
/// Largest length of a counted string.
const MAX_STRING: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok<'a> {
    Num(f64),
    Ptr(i64),
    Word(&'a str),
    /// A counted string: its text is not needed to read the geometry.
    Str,
}

struct Rec<'a> {
    kind: &'a str,
    /// The groups after the identifier, up to the `#`.
    toks: Vec<Tok<'a>>,
}

impl<'a> Rec<'a> {
    /// The data after the common attribute, ID and history groups.
    fn data(&self) -> Option<&[Tok<'a>]> {
        match self.toks.as_slice() {
            [Tok::Ptr(_), Tok::Num(_), Tok::Ptr(_), rest @ ..] => Some(rest),
            _ => None,
        }
    }
}

struct Sat<'a> {
    recs: Vec<Rec<'a>>,
}

/// A pointer: `Some(None)` for null, `Some(Some(i))` for record `i`, `None` for a bad token.
fn link(t: Option<&Tok>) -> Option<Option<usize>> {
    match t? {
        Tok::Ptr(-1) => Some(None),
        Tok::Ptr(n) if *n >= 0 => usize::try_from(*n).ok().map(Some),
        _ => None,
    }
}

fn num(t: Option<&Tok>) -> Option<f64> {
    match t? {
        Tok::Num(v) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn vec3(d: &[Tok], at: usize) -> Option<[f64; 3]> {
    Some([num(d.get(at))?, num(d.get(at + 1))?, num(d.get(at + 2))?])
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Whether two points are the same within `TOL`. A distance that is not a number is not the same.
fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    let d = dist(a, b);
    d.is_finite() && d <= TOL
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

impl<'a> Sat<'a> {
    /// The record `p` points to, if it is of `kind`.
    fn get(&self, p: usize, kind: &str) -> Option<&Rec<'a>> {
        self.recs.get(p).filter(|r| r.kind == kind)
    }

    /// The record a pointer token names, if it is of `kind`; null is `None`.
    fn target(&self, t: Option<&Tok>, kind: &str) -> Option<&Rec<'a>> {
        let p = link(t)??;
        self.get(p, kind)
    }

    /// A vertex's point.
    fn vertex_point(&self, v: usize) -> Option<[f64; 3]> {
        let vd = self.get(v, "vertex")?.data()?;
        let p = self.target(vd.get(1), "point")?;
        vec3(p.data()?, 0)
    }
}

/// The records of SAT text (`body` is the text after the header). `None` for a record with a
/// sequence number, a record without its identifier, text that is not ASCII, or too many records.
fn records(body: &str) -> Option<Vec<Rec<'_>>> {
    let b = body.as_bytes();
    let mut recs = Vec::new();
    let mut cur: Vec<Tok> = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b'#' {
            let (first, rest) = cur.split_first()?;
            let Tok::Word(kind) = *first else { return None };
            recs.push(Rec { kind, toks: rest.to_vec() });
            if recs.len() > MAX_RECORDS {
                return None;
            }
            cur.clear();
            i += 1;
            continue;
        }
        if c == b'@' && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
            // A counted string: its length, one space, then that many characters.
            let mut j = i + 1;
            let mut n = 0usize;
            while let Some(d) = b.get(j).filter(|d| d.is_ascii_digit()) {
                n = n.checked_mul(10)?.checked_add(usize::from(d - b'0'))?;
                if n > MAX_STRING {
                    return None;
                }
                j += 1;
            }
            if b.get(j) == Some(&b' ') {
                j += 1;
            }
            body.get(j..j.checked_add(n)?)?;
            if cur.len() >= MAX_TOKENS {
                return None;
            }
            cur.push(Tok::Str);
            i = j + n;
            continue;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'#' {
            i += 1;
        }
        let word = body.get(start..i)?;
        if word == "End-of-ACIS-data" {
            break;
        }
        let tok = if let Some(p) = word.strip_prefix('$') {
            Tok::Ptr(p.parse().ok()?)
        } else if let Ok(v) = word.parse::<f64>() {
            Tok::Num(v)
        } else {
            Tok::Word(word)
        };
        if cur.len() >= MAX_TOKENS {
            return None;
        }
        cur.push(tok);
    }
    Some(recs)
}

/// The SAT text of the group values in `lines`, with the header and records. Encoded text (each
/// character but a space as `159 - c`) is decoded when its first value is not a number.
fn sat_text(lines: &[&str]) -> Option<String> {
    let first = lines.first()?.split_whitespace().next()?;
    let encoded = first.parse::<f64>().is_err();
    let mut text = String::new();
    for (k, line) in lines.iter().enumerate() {
        if k > 0 {
            text.push('\n');
        }
        if encoded {
            for c in line.chars() {
                if c == ' ' {
                    text.push(' ');
                } else if ('!'..='~').contains(&c) {
                    text.push(char::from(159 - c as u8));
                } else {
                    return None;
                }
            }
        } else {
            text.push_str(line);
        }
        if text.len() > MAX_CHARS {
            return None;
        }
    }
    text.is_ascii().then_some(text)
}

/// Whether a plane's normal is near-vertical: a vertical face has no plan view to draw.
fn vertical(n: [f64; 3]) -> bool {
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    !len.is_finite() || len <= 0.0 || n[2].abs() / len < 1e-6
}

/// A curve an edge lies on, with the parameter it is evaluated at.
enum Curve {
    Line { root: [f64; 3], dir: [f64; 3] },
    Ellipse { centre: [f64; 3], normal: [f64; 3], major: [f64; 3], ratio: f64 },
}

impl Curve {
    fn parse(r: &Rec<'_>) -> Option<Curve> {
        let d = r.data()?;
        match r.kind {
            "straight-curve" => Some(Curve::Line { root: vec3(d, 0)?, dir: vec3(d, 3)? }),
            "ellipse-curve" => {
                // The normal is a unit vector and the major axis lies in the plane it defines, as
                // the minor axis `normal x major` is taken from them without scaling.
                let ratio = num(d.get(9))?;
                let normal = vec3(d, 3)?;
                let major = vec3(d, 6)?;
                let major_len = dot(major, major).sqrt();
                let normal_ok = (dot(normal, normal).sqrt() - 1.0).abs() <= 1e-6;
                let in_plane = dot(normal, major).abs() <= 1e-6 * major_len;
                let ok = ratio > 0.0 && major_len.is_finite() && major_len > 0.0 && normal_ok && in_plane;
                ok.then_some(Curve::Ellipse { centre: vec3(d, 0)?, normal, major, ratio })
            }
            _ => None,
        }
    }

    fn at(&self, t: f64) -> [f64; 3] {
        match self {
            Curve::Line { root, dir } => [0, 1, 2].map(|k| root[k] + t * dir[k]),
            Curve::Ellipse { centre, normal, major, ratio } => {
                let minor = cross(*normal, *major);
                let (s, c) = t.sin_cos();
                [0, 1, 2].map(|k| centre[k] + c * major[k] + s * ratio * minor[k])
            }
        }
    }
}

/// The points of an edge between parameters `sp` and `ep`, in increasing parameter.
fn curve_points(curve: &Curve, sp: f64, ep: f64) -> Option<Vec<[f64; 3]>> {
    match curve {
        Curve::Line { .. } => Some(vec![curve.at(sp), curve.at(ep)]),
        Curve::Ellipse { .. } => {
            let mut sweep = ep - sp;
            if sweep <= 0.0 {
                sweep += std::f64::consts::TAU;
            }
            if !(sweep > 0.0 && sweep <= std::f64::consts::TAU + 1e-9) {
                return None;
            }
            // Eight segments per quarter turn at most, and at least one per edge.
            let steps = ((sweep / (std::f64::consts::FRAC_PI_2 / 8.0)).ceil() as usize).clamp(1, MAX_SEGMENTS);
            Some((0..=steps).map(|i| curve.at(sp + sweep * i as f64 / steps as f64)).collect())
        }
    }
}

/// The points of one coedge, in the order it runs round its loop. `None` unless its edge's
/// vertices lie on the edge's curve at the edge's parameters.
fn coedge_points(sat: &Sat, cd: &[Tok]) -> Option<Vec<[f64; 3]>> {
    let forward = match cd.get(4)? {
        Tok::Word("forward") => true,
        Tok::Word("reversed") => false,
        _ => return None,
    };
    let edge = sat.target(cd.get(3), "edge")?;
    let ed = edge.data()?;
    let sv = link(ed.first())??;
    let sp = num(ed.get(1))?;
    let ev = link(ed.get(2))??;
    let ep = num(ed.get(3))?;
    let curve_idx = link(ed.get(5))??;
    // The edge's own sense, against its curve: only `forward` is read. How a reversed edge stores
    // its parameters is not checked on any file (all 47 edges in the ten regions of the attached
    // file are forward), and reading it wrong would draw an arc on the wrong side of its chord.
    if !matches!(ed.get(6)?, Tok::Word("forward")) {
        return None;
    }
    let curve = Curve::parse(sat.recs.get(curve_idx)?)?;
    let a = sat.vertex_point(sv)?;
    let b = sat.vertex_point(ev)?;
    if !near(curve.at(sp), a) || !near(curve.at(ep), b) {
        return None;
    }
    let mut run = curve_points(&curve, sp, ep)?;
    // A sampled point can overflow between two finite ends; such a run is not a usable outline.
    if !run.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    if !forward {
        run.reverse();
    }
    Some(run)
}

/// The points of a loop, from its first coedge round to that coedge again.
fn loop_points(sat: &Sat, first: usize, loop_index: usize) -> Option<Vec<[f64; 3]>> {
    let mut pts: Vec<[f64; 3]> = Vec::new();
    let mut c = first;
    for _ in 0..=sat.recs.len() {
        let cr = sat.get(c, "coedge")?;
        let cd = cr.data()?;
        if link(cd.get(5))?? != loop_index {
            return None;
        }
        let run = coedge_points(sat, cd)?;
        match pts.last() {
            Some(&last) if !near(last, *run.first()?) => return None,
            Some(_) => pts.extend(run.into_iter().skip(1)),
            None => pts.extend(run),
        }
        if pts.len() > MAX_POINTS {
            return None;
        }
        c = link(cd.first())??;
        if c == first {
            // The loop closes where it started.
            return near(*pts.last()?, pts[0]).then_some(pts);
        }
    }
    None
}

/// Drops the closing point of a loop and points that repeat their neighbour.
fn tidy(mut pts: Vec<[f64; 3]>) -> Option<Vec<[f64; 3]>> {
    pts.dedup_by(|a, b| dist(*a, *b) <= TOL);
    if pts.len() > 1 && dist(pts[0], *pts.last()?) <= TOL {
        pts.pop();
    }
    (pts.len() >= 3).then_some(pts)
}

fn area(pts: &[[f64; 3]]) -> f64 {
    let n = pts.len();
    (0..n).map(|i| pts[i][0] * pts[(i + 1) % n][1] - pts[(i + 1) % n][0] * pts[i][1]).sum::<f64>() / 2.0
}

/// The loops of the region's one face, flattened to plan view, the largest one as the outer
/// loop. `None` when the region cannot be read exactly.
pub(crate) fn outline(lines: &[&str]) -> Option<Vec<HatchLoop>> {
    let text = sat_text(lines)?;
    let mut parts = text.splitn(4, '\n');
    let head = parts.next()?;
    parts.next()?;
    parts.next()?;
    // The header's millimetres-per-unit value (line 3) is not applied: coordinates are taken in the
    // drawing's units. Not checked against a file whose value is not the one in the fixtures.
    let body = parts.next().unwrap_or("");
    if head.split_whitespace().next()?.parse::<f64>().ok()? != VERSION {
        return None;
    }
    let sat = Sat { recs: records(body)? };
    let faces: Vec<usize> = sat.recs.iter().enumerate().filter(|(_, r)| r.kind == "face").map(|(i, _)| i).collect();
    if faces.len() != MAX_FACES {
        return None;
    }
    let face = faces[0];
    let fd = sat.recs[face].data()?;
    let surface = sat.target(fd.get(4), "plane-surface")?;
    let sd = surface.data()?;
    if vertical(vec3(sd, 3)?) {
        return None;
    }
    // The owning body places the face by its transform, which is its last field. A null pointer is
    // no transform, so the face is in drawing coordinates. Any other transform is not read: the
    // region stays undrawn, and so does one whose shell, lump or body cannot be reached.
    let shell = sat.target(fd.get(2), "shell")?;
    let lump = sat.target(shell.data()?.get(4), "lump")?;
    let body = sat.target(lump.data()?.get(2), "body")?;
    if link(body.data()?.get(2))?.is_some() {
        return None;
    }
    let mut loops: Vec<Vec<[f64; 3]>> = Vec::new();
    let mut total_points = 0usize;
    let mut next = Some(link(fd.get(1))??);
    while let Some(li) = next {
        if loops.len() >= MAX_REGION_LOOPS {
            return None;
        }
        let ld = sat.get(li, "loop")?.data()?;
        if link(ld.get(2))?? != face {
            return None;
        }
        let first = link(ld.get(1))??;
        let pts = loop_points(&sat, first, li)?;
        total_points += pts.len();
        if total_points > MAX_POINTS {
            return None;
        }
        loops.push(tidy(pts)?);
        next = link(ld.first())?;
    }
    if loops.is_empty() || loops.iter().map(Vec::len).sum::<usize>() > MAX_POINTS {
        return None;
    }
    // The products of a loop's coordinates can overflow between finite points: an area that is not
    // a number would rank above every real one and mark the wrong loop as the outer one.
    let areas: Vec<f64> = loops.iter().map(|l| area(l).abs()).collect();
    if !areas.iter().all(|a| a.is_finite()) {
        return None;
    }
    let outer = (0..loops.len()).max_by(|&a, &b| areas[a].total_cmp(&areas[b]))?;
    Some(
        loops
            .iter()
            .enumerate()
            .map(|(i, pts)| HatchLoop {
                vertices: pts.iter().map(|p| PolyVertex::new(Vec2::new(p[0], p[1]))).collect(),
                outer: i == outer,
                boundary_flags: None,
                sources: Vec::new(),
            })
            .collect(),
    )
}
