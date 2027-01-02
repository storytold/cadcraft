use super::common::{T, common, entity_groups, first_outside_app, ocs, off_axis, outside_app, plan_frame, plan_of_tilted, run_points, tilted};
use super::hatch::{CurvePoints, hatch};
use super::mtext_dxf;
use super::text::{attdef, attrib_modes, attrib_props, attrib_text_groups, flatten_tilted, mtext_from, multiline_attrib, split_embedded, text_from};
use super::{
    Arc, Attrib, AttribModes, Circle, Common, DimKind, Dimension, Ellipse, EntityKind, Face3d, Handle, HashMap, Helix, HelixConstrain, Insert,
    Leader, Line, LwPolyline, MAX_FRAME_CHARS, Point, PolyVertex, Polyline3d, RawTag, RayLine, Rx, Solid, Spline, Table, TableCell, Tag, Tolerance,
    Unknown, Vec2, Vec3, Viewport, ViewportUcs, Wipeout, record_slices,
};
use cadcraft_doc::PolyfaceMesh;
use cadcraft_geom::{Mat3, Mat4};

/// VIEWPORT groups that are not kept raw in [`Viewport::extra`]: those read into the model, and
/// the view twist, direction and target (51, 16, 17), which say where the view centre is measured
/// from: carried along while the centre is written in drawing coordinates, they would move the
/// view on the next read.
const VIEWPORT_NOT_EXTRA: &[i32] = &[
    10, 20, 30, 40, 41, 68, 69, 12, 22, 45, 90, 340, 341, 331, 71, 110, 120, 130, 111, 121, 131, 112, 122, 132, 79, 146, 345, 346, 51, 16, 26, 36,
    17, 27, 37,
];

/// The values a viewport nobody set anything on has for the groups below: what the DWG writer
/// (the bridge's) puts in every viewport, and the DXF Reference's defaults. A group at its default
/// is not "extra" data: a default viewport reads back with no extras, a changed one keeps its
/// group. Each entry is a group code with its default; `(x, y)` pairs (13/23 snap base,
/// 14/24 snap spacing, 15/25 grid spacing) are default only together.
const VIEWPORT_DEFAULTS: &[(i32, f64)] = &[
    (13, 0.0),
    (23, 0.0),
    (14, 10.0),
    (24, 10.0),
    (15, 10.0),
    (25, 10.0),
    // Lens length, front and back clip planes, snap angle, circle sides, render mode, major grid.
    (42, 50.0),
    (43, 0.0),
    (44, 0.0),
    (50, 0.0),
    (72, 1000.0),
    (281, 0.0),
    (61, 5.0),
    // Shade plot mode.
    (170, 0.0),
];

/// The group that goes with `code` in a coordinate pair (13/23, 14/24, 15/25).
fn pair_of(code: i32) -> Option<i32> {
    match code {
        13..=15 => Some(code + 10),
        23..=25 => Some(code - 10),
        _ => None,
    }
}

/// Is the group `code` of `groups` at its default (see [`VIEWPORT_DEFAULTS`])? A value that
/// doesn't read as a number is not.
fn at_default(groups: &[RawTag], code: i32, value: &str) -> bool {
    let is = |c: i32, v: &str| {
        VIEWPORT_DEFAULTS.iter().find(|(k, _)| *k == c).is_some_and(|(_, d)| v.trim().parse::<f64>().is_ok_and(|x| (x - d).abs() < 1e-9))
    };
    is(code, value)
        && match pair_of(code) {
            Some(other) => groups.iter().find(|t| t.code == other).is_some_and(|t| is(other, &t.value)),
            None => true,
        }
}

/// Most groups kept raw on one viewport (a VIEWPORT record has about forty).
const MAX_VIEWPORT_EXTRA: usize = 512;

/// The groups of a VIEWPORT's own subclass (after `100 AcDbViewport`, before any xdata).
fn viewport_groups(tags: &[Tag]) -> &[Tag] {
    let Some(start) = tags.iter().position(|t| t.code == 100 && t.str().trim() == "AcDbViewport") else { return &[] };
    let rest = tags.get(start + 1..).unwrap_or(&[]);
    rest.get(..rest.iter().position(|t| t.code == 100 || t.code >= 1000).unwrap_or(rest.len())).unwrap_or(&[])
}

/// A VIEWPORT's own UCS (groups 110–112, 79, 146), if it has one. The named and base UCS (345,
/// 346) are table handles, resolved once the UCS table is known ([`entity_extras`]).
fn viewport_ucs(tags: &[Tag]) -> Option<ViewportUcs> {
    let g = viewport_groups(tags);
    // Any UCS group, the base UCS handle (346) alone too: a viewport that only names its base
    // UCS keeps it.
    if !g.iter().any(|t| matches!(t.code, 110 | 111 | 112 | 345 | 346)) {
        return None;
    }
    let t = T(g);
    let has = |c: i32| g.iter().any(|t| t.code == c);
    let (origin, x_axis, y_axis) =
        (t.p(110), if has(111) { t.p(111) } else { Vec3::new(1.0, 0.0, 0.0) }, if has(112) { t.p(112) } else { Vec3::new(0.0, 1.0, 0.0) });
    // Unreadable numbers come through as 0, so a broken axis is one with no length.
    let finite = [origin, x_axis, y_axis].iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
    if !finite || x_axis.len() <= 1e-12 || y_axis.len() <= 1e-12 {
        return None;
    }
    // The World UCS of a viewport that names no UCS and keeps none of its own (UCSVP 0) is what a
    // viewport nobody gave a UCS reads as (a DWG writes one for every viewport): no UCS.
    let ortho = t.i(79).unwrap_or(0);
    let nothing_named = !g.iter().any(|t| matches!(t.code, 345 | 346)) && crate::dxf_ext::read_ucs_names(tags) == (None, None);
    let identity = origin.len() <= 1e-12
        && (x_axis - Vec3::new(1.0, 0.0, 0.0)).len() <= 1e-12
        && (y_axis - Vec3::new(0.0, 1.0, 0.0)).len() <= 1e-12
        && t.f(146).unwrap_or(0.0) == 0.0
        && ortho == 0;
    if identity && nothing_named && t.i(71) != Some(1) {
        return None;
    }
    Some(ViewportUcs {
        origin,
        x_axis,
        y_axis,
        elevation: t.f(146).filter(|e| e.is_finite()).unwrap_or(0.0),
        ortho: t.i(79).and_then(|o| u8::try_from(o).ok()).filter(|o| *o <= 6).unwrap_or(0),
        named: None,
        base: None,
    })
}

/// A VIEWPORT's groups CADCraft doesn't model, as read ([`VIEWPORT_NOT_EXTRA`]), plus those of
/// CADCraft's xdata copy that the record lacks (a DWG drops some).
fn viewport_extra(tags: &[Tag], from_dwg: bool) -> Vec<RawTag> {
    // Only groups that can stand inside the AcDbViewport subclass: no record start (0), handle (5,
    // 105), subclass (100), group brace (102) or xdata (1000 on), which written back would break
    // the record or give it a second handle.
    let own_group = |code: i32| (1..1000).contains(&code) && !matches!(code, 5 | 100 | 102 | 105);
    // The record's own pointer groups stay: they are remapped with the record.
    let mut out: Vec<RawTag> = viewport_groups(tags)
        .iter()
        .filter(|t| own_group(t.code) && !VIEWPORT_NOT_EXTRA.contains(&t.code))
        .take(MAX_VIEWPORT_EXTRA)
        .map(|t| RawTag { code: t.code, value: t.str() })
        .collect();
    for (code, value) in crate::dxf_ext::read_extra(tags) {
        if out.len() >= MAX_VIEWPORT_EXTRA {
            break;
        }
        if own_group(code) && !VIEWPORT_NOT_EXTRA.contains(&code) && !crate::dxf_raw::is_pointer(code) && !out.iter().any(|t| t.code == code) {
            out.push(RawTag { code, value });
        }
    }
    // The DWG bridge writes an empty style sheet and UCS-at-origin 0 even for a viewport
    // without its own UCS. Keep nonempty styles and nondefault UCS-icon settings.
    let no_ucs = viewport_ucs(tags).is_none();
    let keep: Vec<bool> = out
        .iter()
        .map(|t| {
            !at_default(&out, t.code, &t.value)
                && !(from_dwg && t.code == 1 && t.value.is_empty())
                && !(from_dwg && no_ucs && t.code == 74 && t.value.trim().parse::<i32>().ok() == Some(0))
        })
        .collect();
    let mut keep = keep.into_iter();
    out.retain(|_| keep.next().unwrap_or(true));
    out
}

/// Parse one entity record. POLYLINE/INSERT followers are handled by the caller.
pub(super) fn entity(kind: &str, tags: &[Tag]) -> Option<(Common, EntityKind)> {
    entity_with_table_budget(kind, tags, &mut 4_000_000, &mut CurvePoints::default(), false)
}

/// Parse one entity while charging materialized table cells to the caller's shared import budget.
/// An ARC, with its angles run the other way in a mirrored OCS.
fn arc(c: &Common, t: &T) -> Arc {
    let mut a = Arc { center: ocs(c, t.p(10)), radius: t.fd(40, 1.0).abs(), start: t.fd(50, 0.0).to_radians(), end: t.fd(51, 360.0).to_radians() };
    if c.extrusion.z < 0.0 {
        // Mirrored OCS: angles run the other way.
        let (s, e) = (std::f64::consts::PI - a.end, std::f64::consts::PI - a.start);
        a.start = cadcraft_geom::norm_angle(s);
        a.end = cadcraft_geom::norm_angle(e);
    }
    a
}

fn ellipse(c: &Common, t: &T) -> Ellipse {
    let mut e = Ellipse {
        center: t.p(10),
        major: t.p(11),
        ratio: t.fd(40, 1.0).clamp(1e-9, 1.0),
        start: t.fd(41, 0.0),
        end: t.fd(42, std::f64::consts::TAU),
    };
    if c.extrusion.z < 0.0 && (cadcraft_geom::ccw_sweep(e.start, e.end) - std::f64::consts::TAU).abs() > 1e-9 {
        // Centre and major axis are WCS, but the minor axis is extrusion × major: with (0,0,-1)
        // it points the other way, so parameter t lands where -t does in the XY plane. A full
        // ellipse is symmetric and stays as it is.
        let (s, e2) = (-e.end, -e.start);
        e.start = cadcraft_geom::norm_angle(s);
        e.end = cadcraft_geom::norm_angle(e2);
    }
    e
}

/// A LWPOLYLINE, or the region CADCraft wrote as one.
fn lwpolyline(tags: &[Tag], c: &mut Common, t: &T) -> Option<EntityKind> {
    let mut verts = Vec::new();
    let mut cur: Option<PolyVertex> = None;
    for tg in tags {
        match tg.code {
            10 => {
                if let Some(v) = cur.take() {
                    verts.push(v);
                }
                cur = Some(PolyVertex { p: Vec2::new(tg.f64(), 0.0), ..Default::default() });
            }
            20 => {
                if let Some(v) = cur.as_mut() {
                    v.p.y = tg.f64();
                }
            }
            40 => {
                if let Some(v) = cur.as_mut() {
                    v.start_width = tg.f64();
                }
            }
            41 => {
                if let Some(v) = cur.as_mut() {
                    v.end_width = tg.f64();
                }
            }
            42 => {
                if let Some(v) = cur.as_mut() {
                    v.bulge = tg.f64();
                }
            }
            _ => {}
        }
    }
    verts.extend(cur);
    let flags = t.i(70).unwrap_or(0);
    let mut elevation = t.fd(38, 0.0);
    if tilted(c.extrusion, || run_points(&verts, elevation, flags & 1 != 0)) {
        // In a tilted plane: drawn as seen from above, at the vertices' mean height, its
        // vertices now plan coordinates.
        (verts, elevation) = plan_of_tilted(c.extrusion, elevation, &verts, flags & 1 != 0);
        thickness_along_z(c);
        c.extrusion = Vec3::Z;
    } else if c.extrusion.z < 0.0 {
        for v in &mut verts {
            v.p.x = -v.p.x;
            v.bulge = -v.bulge;
        }
    }
    let pl = LwPolyline { vertices: verts, closed: flags & 1 != 0, const_width: t.fd(43, 0.0), elevation, plinegen: flags & 128 != 0 };
    // A region CADCraft wrote as polylines (`dxf_region`).
    crate::dxf_region::from_polyline(tags, pl)
}

fn spline(t: &T, from_dwg: bool) -> Spline {
    let degree = t.i(71).unwrap_or(3).clamp(1, 10) as usize;
    let knots = t.all_f(40);
    let control = t.pts(10);
    let weights = t.all_f(41);
    let mut fit = t.pts(11);
    let flags = t.i(70).unwrap_or(0);
    let closed = flags & 1 != 0;
    // AutoCAD ends a closed spline's fit points with the first again; here it is implied.
    let closing = closed && fit.len() > 3 && fit.first().zip(fit.last()).is_some_and(|(a, b)| a.near(*b, 1e-12));
    if closing {
        fit.pop();
    }
    let tangent = |c: i32| t.f(c).map(|_| t.p(c).xy());
    // AutoCAD writes no fit tolerance as 1e-10; read as a tolerance, an approximation could meet it.
    let tolerance = t.fd(44, 0.0);
    let tolerance = if tolerance <= 1e-10 { 0.0 } else { tolerance };
    // The square-root or uniform knot spacing the file states for the fit data (the writer's bits).
    let stated = match flags & 0x1e0 {
        64 => Some(cadcraft_geom::KnotParam::SqrtChord),
        128 => Some(cadcraft_geom::KnotParam::Uniform),
        _ => None,
    };
    // A DWG fit-point record keeps fit data and its knot spacing, not knots: the converter's knots
    // are its own clamped interpolation, so a square-root or uniform one is rebuilt as ours. A DXF
    // has the curve's own knots and control points, which stay; there the spacing is for later
    // refits.
    let spacing = stated.filter(|_| from_dwg);
    // AutoCAD takes a 12/13 tangent with its length (for a closed spline, its tangent where it
    // closes), keeps it through fit-point edits and writes it back as it read it.
    let fit_opts = cadcraft_geom::FitOptions { knots: stated.unwrap_or_default(), start_tangent: tangent(12), end_tangent: tangent(13), tolerance }
        .sanitized_keeping_length();
    if from_dwg && closing && fit_opts.start_tangent.is_none() && fit_opts.end_tangent.is_none() {
        corner_at_the_first(&mut fit);
    }
    let mut sp = Spline { degree, knots, control, weights, fit: fit.clone(), closed, fit_opts };
    // Rebuilt only while the fitter passes through the points: an open fit of up to
    // MAX_INTERP_POINTS, a closed one of one fewer (its fallback adds a point). Above that it makes
    // them control points, so the converter's curve, which passes through them, is kept with the
    // spacing for later refits. The cap also bounds the work the rebuild adds to reading the
    // converter's output.
    let most = cadcraft_geom::MAX_INTERP_POINTS - usize::from(closed);
    let rebuilt = (2..=most).contains(&fit.len());
    // The converter's interpolation also takes an end tangent as a direction, so one of another
    // length than 1 is rebuilt as ours, which takes the length. Only in plan: ours has no heights.
    let heights = t.all_f(31);
    let level = heights.windows(2).all(|w| w.first() == w.get(1));
    let sized = |v: Vec3| v.z == 0.0 && v.len() > 1e-12 && (v.len() - 1.0).abs() > 1e-9;
    let stretched = from_dwg && level && [12, 13].into_iter().any(|c| t.f(c).is_some() && sized(t.p(c)));
    if (spacing.is_some() || stretched) && rebuilt || !sp.is_valid() && fit.len() >= 2 {
        sp = Spline::fit_with_end_derivatives(&fit, sp.closed, fit_opts);
    } else if !sp.is_valid() && sp.control.len() >= 2 {
        sp = Spline::from_control(sp.control.clone(), degree);
    } else if stated.is_none() && fit.len() >= 3 {
        // A file that doesn't state the spacing: recover it from the knots for later refits. They
        // don't always show it (four fit points with free ends have no knot inside).
        sp.fit_opts.knots = sp.infer_knot_param();
    }
    // The writer gives every closed spline its curve's tangents where it closes, but only one
    // built as AutoCAD's closed fit spline keeps them (as `Spline::fit_with` stores them); for the
    // others a refit takes none, before a save or after it.
    if sp.closed && !keeps_closing_tangent(&sp) {
        sp.fit_opts.start_tangent = None;
        sp.fit_opts.end_tangent = None;
    }
    sp
}

/// A DWG's fit data without end tangents gives the curve free ends, so where such a spline closes
/// it has a corner. A closed fit keeps a corner as a fit point given twice, and the one where it
/// closes as its first: so the fit points give the curve the file has, and a refit through them
/// keeps the corner. A list that has a fit point twice there already stays as it is.
fn corner_at_the_first(fit: &mut Vec<Vec2>) {
    let Some(first) = fit.first().copied() else { return };
    if [fit.get(1), fit.last()].into_iter().flatten().all(|q| !q.near(first, 1e-12)) {
        fit.insert(0, first);
    }
}

/// A closed spline that keeps a tangent where it closes: AutoCAD's closed fit spline, with three
/// fit points or more, no kink (a fit point twice in a row) and clamped knots (periodic knots,
/// square-root, uniform or within a fit tolerance, wrap round).
fn keeps_closing_tangent(sp: &Spline) -> bool {
    let kinked = sp.fit.windows(2).any(|w| w.first().zip(w.get(1)).is_some_and(|(a, b)| a.near(*b, 1e-12)));
    sp.fit.len() >= 3 && !kinked && !sp.wraps()
}

pub(super) fn entity_with_table_budget(
    kind: &str,
    tags: &[Tag],
    table_cells_left: &mut usize,
    curves: &mut CurvePoints,
    from_dwg: bool,
) -> Option<(Common, EntityKind)> {
    // The paper-space viewport our writer adds (dxf_write::paper_view) stays implicit.
    if kind == "VIEWPORT" && crate::dxf_ext::is_paper_view(tags) {
        return None;
    }
    let t = T(tags);
    let mut c = common(&t);
    let k = match kind {
        "LINE" => EntityKind::Line(Line { a: t.p(10), b: t.p(11) }),
        "POINT" => EntityKind::Point(Point { p: t.p(10), angle: t.fd(50, 0.0).to_radians() }),
        "CIRCLE" => EntityKind::Circle(Circle { center: ocs(&c, t.p(10)), radius: t.fd(40, 1.0).abs() }),
        "ARC" => EntityKind::Arc(arc(&c, &t)),
        "ELLIPSE" => EntityKind::Ellipse(ellipse(&c, &t)),
        "LWPOLYLINE" => lwpolyline(tags, &mut c, &t)?,
        "SPLINE" => EntityKind::Spline(spline(&t, from_dwg)),
        "HELIX" => EntityKind::Helix(helix(tags)),
        "RAY" => EntityKind::Ray(RayLine { base: t.p(10), dir: t.p(11) }),
        "XLINE" => EntityKind::XLine(RayLine { base: t.p(10), dir: t.p(11) }),
        "TEXT" => {
            let mut tx = text_from(&t, false);
            let n = c.extrusion;
            // A text in a tilted plane: its insertion point, alignment point and rotation are in that
            // plane's OCS, so reading them as WCS ones puts the text millions of units away in a
            // drawing near UTM coordinates, and it runs the wrong way as well. Text cannot hold a
            // tilted plane, so place it where the drawing has it as seen from above and turn it by
            // the plane's x axis, as a tilted LWPOLYLINE is read (#1886, #2584).
            //
            // Only the Z-up plane is done here. A mirrored one (z < 0) is already taken apart by
            // `text_from`'s `mirror_text`, which maps the anchors through the same frame and swaps
            // the justification to keep the readable footprint; projecting them a second time would
            // move them twice, and its swapped footprint needs the turn derived from the original
            // OCS angle, which is a separate change.
            if n.z >= 0.0 && off_axis(n) {
                let (m, angle) = plan_frame(n, tx.rotation);
                tx.insert = m.apply(tx.insert);
                if let Some(a) = tx.align_pt.as_mut() {
                    *a = m.apply(*a);
                }
                tx.rotation = angle;
                // Its points are plan coordinates now, so the plane it was drawn in is spent.
                c.extrusion = Vec3::Z;
            }
            EntityKind::Text(tx)
        }
        "MTEXT" => EntityKind::MText(mtext_from(tags, &c)),
        "ATTDEF" => EntityKind::AttDef(attdef(tags, &mut c)),
        "INSERT" => EntityKind::Insert(block_reference(&t, &c)),
        "DIMENSION" => {
            let ty = t.i(70).unwrap_or(0) & 0x0f;
            let kind = match ty {
                0 => DimKind::Linear { rotation: t.fd(50, 0.0).to_radians() },
                1 => DimKind::Aligned,
                2 => DimKind::Angular,
                3 => DimKind::Diameter,
                4 => DimKind::Radius,
                5 => DimKind::Angular3P,
                // Group 51 is minus the angle from the OCS X axis to the UCS X axis.
                // Tilt can make the projected axes oblique, so project the measured one.
                // Without the group, keep measuring along the world axes as before.
                6 => {
                    let x_type = t.i(70).unwrap_or(0) & 64 != 0;
                    let angle = t.f(51);
                    let mut kind = DimKind::Ordinate { x_type, rotation: -angle.unwrap_or_default().to_radians() };
                    if angle.is_some() {
                        let m = Mat4::ocs(c.extrusion).m;
                        kind.transform_ordinate_axis(&Mat3 { a: m[0][0], b: m[1][0], c: m[0][1], d: m[1][1], ..Mat3::IDENTITY });
                    }
                    kind
                }
                8 => DimKind::ArcLength,
                _ => DimKind::Aligned,
            };
            EntityKind::Dimension(Dimension {
                kind,
                defpt: t.p(10),
                // The text midpoint is the one OCS point of a DIMENSION.
                text_mid: if c.extrusion.z < 0.0 { ocs(&c, t.p(11)) } else { t.p(11) },
                p13: t.p(13),
                p14: t.p(14),
                p15: t.p(15),
                p16: t.p(16),
                text: mtext_dxf::decode_line(&t.s(1).unwrap_or_default()),
                style: t.s(3).unwrap_or_else(|| "Standard".into()),
                measurement: t.fd(42, 0.0),
                text_rotation: t.fd(53, 0.0).to_radians(),
                user_text_pos: t.i(70).unwrap_or(0) & 128 != 0,
                block: t.s(2).filter(|s| !s.is_empty()),
                insertion_point: t.p(12),
                overrides: Default::default(),
                assoc: Vec::new(),
                marks: Default::default(),
            })
        }
        "LEADER" => EntityKind::Leader(Leader {
            // Each group 10 starts a vertex. Scope Y/Z to it so an omitted Z cannot
            // shift a later vertex's elevation onto this one.
            vertices: t
                .all_f(10)
                .into_iter()
                .zip(tags.split(|tag| tag.code == 10).skip(1))
                .map(|(x, vertex)| {
                    let v = T(vertex);
                    Vec3::new(x, v.fd(20, 0.0), v.fd(30, 0.0))
                })
                .collect(),
            arrow: t.i(71).unwrap_or(1) != 0,
            spline: t.i(72).unwrap_or(0) != 0,
            style: t.s(3).unwrap_or_else(|| "Standard".into()),
            // Its DSTYLE overrides need the file's handle maps: they follow in `entity_extras`.
            overrides: Default::default(),
        }),
        // Names behind handles follow in `entity_extras` and `Objects::apply`.
        "MULTILEADER" | "MLEADER" => EntityKind::MLeader(crate::dxf_mleader::read(tags)),
        "SOLID" | "TRACE" => {
            let corners = [t.p(10), t.p(11), t.p(12), if t.f(13).is_some() { t.p(13) } else { t.p(12) }];
            let corners = corners.map(|p| ocs(&c, p));
            if kind == "SOLID" { EntityKind::Solid(Solid { corners }) } else { EntityKind::Trace(Solid { corners }) }
        }
        "MLINE" => EntityKind::MLine(crate::dxf_mline::read_entity(tags)),
        "3DFACE" => EntityKind::Face3d(Face3d { corners: [t.p(10), t.p(11), t.p(12), t.p(13)], hidden_edges: t.i(70).unwrap_or(0) as u8 }),
        "HATCH" => {
            let mut k = hatch(tags, &t, curves)?;
            if let EntityKind::Hatch(h) = &mut k
                && tilted(c.extrusion, || h.loops.iter().flat_map(|l| run_points(&l.vertices, h.elevation, true)))
            {
                // In a tilted plane (a terrain face, a slope): the boundary as seen from above,
                // at its mean height, and the pattern direction and origin projected the same way.
                let n = c.extrusion;
                let m = cadcraft_geom::Mat4::ocs(n);
                let (mut sum, mut count) = (0.0, 0usize);
                for l in &mut h.loops {
                    let (v, z) = plan_of_tilted(n, h.elevation, &l.vertices, true);
                    sum += z * v.len() as f64;
                    count += v.len();
                    l.vertices = v;
                }
                // The pattern keeps the spacing and dashes of its plane: only its direction turns.
                let plan_angle = |a: f64| {
                    let dir = m.apply(Vec3::new(a.cos(), a.sin(), 0.0)).xy();
                    if dir.len() > 1e-9 { cadcraft_geom::norm_angle(dir.y.atan2(dir.x)) } else { a }
                };
                if !h.solid {
                    h.angle = plan_angle(h.angle);
                }
                // Project the direction before reflecting the highlight around it.
                // A tilted plane foreshortens one axis, so turning first would
                // change the angle between the gradient and its highlight.
                if let Some(g) = h.gradient.as_mut() {
                    let direction = plan_angle(g.angle);
                    g.angle = if n.z < 0.0 { cadcraft_geom::norm_angle(direction - 2.0 * g.highlight_turn()) } else { direction };
                }
                h.origin = m.apply(Vec3::new(h.origin.x, h.origin.y, h.elevation)).xy();
                if count > 0 {
                    h.elevation = sum / count as f64;
                }
                c.extrusion = Vec3::Z;
            } else if c.extrusion.z < 0.0
                && let EntityKind::Hatch(h) = &mut k
            {
                // Boundary in the mirrored OCS, like LWPOLYLINE; the pattern and gradient
                // directions mirror too.
                for v in h.loops.iter_mut().flat_map(|l| l.vertices.iter_mut()) {
                    v.p.x = -v.p.x;
                    v.bulge = -v.bulge;
                }
                if !h.solid {
                    let ocs_angle = h.angle;
                    h.angle = cadcraft_geom::norm_angle(std::f64::consts::PI - h.angle);
                    super::hatch::mirror_pattern_lines(&mut h.pattern_lines, h.origin, h.scale, ocs_angle, h.angle);
                }
                if let Some(g) = h.gradient.as_mut() {
                    g.angle = g.mirrored_angle(std::f64::consts::PI);
                }
            }
            k
        }
        "ACAD_TABLE" => EntityKind::Table(acad_table(tags, table_cells_left)),
        "VIEWPORT" => EntityKind::Viewport({
            // View twist (group 51, degrees).
            let twist = t.f(51).map_or(0.0, |a| cadcraft_geom::norm_angle(a.to_radians()));
            // View direction: (0,0,-1) is a view from below; any other is shown as a plan view.
            let dir = t.p(16);
            let from_below = dir.z < 0.0 && dir.xy().len() <= -dir.z * 1e-6;
            Viewport {
                center: t.p(10),
                width: t.fd(40, 1.0),
                height: t.fd(41, 1.0),
                // 12/22 is in display coordinates, whose origin is the view target 17/27/37.
                view_center: if from_below {
                    crate::dxf_ext::below_center_to_model(t.p(12).xy(), twist, t.p(17).xy())
                } else {
                    t.view_center(12, 17, twist)
                },
                view_height: t.fd(45, 1.0),
                // ZWCAD writes -1 (unknown): 0 here, numbered in order by the reader (#1463).
                // Group 69 is 16-bit: other out-of-range values are unknown too, never truncated.
                id: t.i(69).filter(|i| (1..=32767).contains(i)).unwrap_or(0) as u32,
                locked: t.i(90).unwrap_or(0) & 16384 != 0,
                frozen_layers: crate::dxf_ext::read_frozen(tags),
                layer_colors: crate::dxf_ext::read_layer_colors(tags),
                // Status flags: 65536 = non-rectangular clipping (by the 340 entity), 131072 = off.
                clip: t.s(340).and_then(|h| Handle::parse_hex(&h)).filter(|h| h.0 != 0 && t.i(90).unwrap_or(0) & 65536 != 0),
                on: t.i(90).unwrap_or(0) & 131072 == 0,
                twist,
                from_below,
                ucs: viewport_ucs(tags),
                ucs_per_viewport: t.i(71) == Some(1),
                extra: viewport_extra(tags, from_dwg),
            }
        }),
        "WIPEOUT" => {
            let o = t.p(10);
            let u = t.p(11);
            let v = t.p(12);
            // Clip vertices are in pixel space: origin at the image's top-left corner, y pointing down.
            let mut clip = t.pts(14);
            // A rectangular boundary (type 1) is stored as two opposite corners: the rectangle
            // between them, in pixel space, so that it turns with the image's vectors.
            // The boundary type outside application groups, whose codes are the application's.
            let kind = outside_app(t.0).find(|(_, g)| g.code == 71).map(|(_, g)| g.i64());
            if kind == Some(1)
                && let [a, c] = clip[..]
            {
                clip = vec![a, Vec2::new(c.x, a.y), c, Vec2::new(a.x, c.y)];
            }
            let pts: Vec<Vec2> = clip.into_iter().map(|q| o.xy() + u.xy() * (q.x + 0.5) + v.xy() * (0.5 - q.y)).collect();
            EntityKind::Wipeout(Wipeout { boundary: pts })
        }
        // The file path comes from the IMAGEDEF object (`dxf_image::resolve`).
        "IMAGE" => EntityKind::Image(crate::dxf_image::read_entity(tags)),
        "TOLERANCE" => {
            let dir = t.p(11);
            let dir = if dir.xy().is_finite() && dir.xy().len() > 1e-12 { dir } else { Vec3::new(1.0, 0.0, 0.0) };
            EntityKind::Tolerance(Tolerance {
                insert: t.p(10),
                dir,
                style: t.s(3).unwrap_or_else(|| "Standard".into()),
                text: t.s(1).unwrap_or_default().chars().take(MAX_FRAME_CHARS).collect(),
            })
        }
        other => EntityKind::Unknown(Unknown {
            dxf_type: other.to_string(),
            tags: tags.iter().map(|tg| RawTag { code: tg.code, value: tg.str() }).collect(),
            graphics: Vec::new(),
        }),
    };
    Some((c, k))
}

/// The groups of another program's table from its `AcDbTable` subclass on, without extended data,
/// when they can be written back as they are: none holds a handle or names an object other than
/// the table style (342) and the block record (343), which the writer points at its own. A table
/// with a field or a block in a cell names one (a pointer group), and is written from the model
/// instead.
fn keepable_table_groups(tags: &[Tag]) -> Option<Vec<RawTag>> {
    let start = tags.iter().position(|x| x.code == 100 && x.str() == "AcDbTable")? + 1;
    let tail = tags.get(start..).unwrap_or(&[]);
    let end = tail.iter().position(|x| x.code >= 1000).unwrap_or(tail.len());
    let groups = tail.get(..end).unwrap_or(&[]);
    // Subclass markers inside the range mean a layout this does not know.
    // Handles (5, 105), pointers (the file's own classification, but for 342/343) and anything
    // negative are not written back as read.
    let pointer = |c: i32| c < 0 || matches!(c, 5 | 105) || (crate::dxf_raw::is_pointer(c) && c != 342 && c != 343);
    (!groups.iter().any(|x| x.code == 100 || pointer(x.code))).then(|| groups.iter().map(|x| RawTag { code: x.code, value: x.str() }).collect())
}

/// An ACAD_TABLE entity: sizes, cell texts and merges (DXF Reference), plus CADCraft's
/// title/header flags, text height and style name from xdata when present.
pub(super) fn acad_table(tags: &[Tag], table_cells_left: &mut usize) -> Table {
    const MAX_CELLS: usize = 1_000_000;
    let start = tags.iter().position(|x| x.code == 100 && x.str() == "AcDbTable").unwrap_or(0);
    let tail = tags.get(start..).unwrap_or(&[]);
    let first_cell = tail.iter().position(|x| x.code == 171).unwrap_or(tail.len());
    let head = T(tail.get(..first_cell).unwrap_or(&[]));
    let mut rows = usize::try_from(head.i(91).unwrap_or(0)).unwrap_or(0).min(10_000);
    let mut cols = usize::try_from(head.i(92).unwrap_or(0)).unwrap_or(0).min(10_000);
    // Large declared sizes must be backed by cell records (no allocation from a bare count).
    let n_cells = tail.iter().filter(|x| x.code == 171).count();
    let declared = rows.saturating_mul(cols);
    // A table with no rows or no columns has no cells: keep neither dimension, so its row heights
    // and column widths (allocated per dimension, outside the cell budget) are not allocated.
    if declared == 0 || declared > MAX_CELLS || (declared > 10_000 && n_cells < declared) {
        rows = 0;
        cols = 0;
    }
    // Charge before any cell vector is materialized, including discarded tables.
    let count = rows.saturating_mul(cols);
    match table_cells_left.checked_sub(count) {
        Some(left) => *table_cells_left = left,
        None => return Table { insert: T(tags).p(10), ..Table::default() },
    }
    let size = |v: f64| if v.is_finite() && v > 0.0 { v } else { 0.27 };
    let mut row_heights: Vec<f64> = head.all_f(141).into_iter().take(rows).map(size).collect();
    row_heights.resize(rows, 0.27);
    let mut col_widths: Vec<f64> = head.all_f(142).into_iter().take(cols).map(size).collect();
    col_widths.resize(cols, 2.5);
    // Cells, row-major, each starting at a 171 group; xdata ends the last one.
    let body = tail.get(first_cell..).unwrap_or(&[]);
    let body = body.get(..body.iter().position(|x| x.code >= 1000).unwrap_or(body.len())).unwrap_or(&[]);
    let mut flat: Vec<TableCell> = Vec::new();
    let mut i = 0;
    while let Some(t0) = body.get(i) {
        if flat.len() >= rows * cols {
            break;
        }
        i += 1;
        if t0.code != 171 {
            continue;
        }
        let end = body.get(i..).and_then(|r| r.iter().position(|x| x.code == 171)).map(|p| i + p).unwrap_or(body.len());
        let cell = body.get(i..end).unwrap_or(&[]);
        i = end;
        let c = T(cell);
        let text: String = if cell.iter().any(|x| x.code == 1) {
            let mut text: String = cell.iter().filter(|x| x.code == 2 || x.code == 3).map(Tag::str).collect();
            text.push_str(&c.s(1).unwrap_or_default());
            text
        } else {
            cell.iter().filter(|x| x.code == 302 || x.code == 303).map(Tag::str).collect()
        };
        let span = |code: i32| c.i(code).and_then(|v| u32::try_from(v).ok());
        // A merge starts at the cell whose span (rows 176, columns 175) is more than one cell.
        // Its own merged flag (173) varies by writer: CADCraft sets it, while AutoCAD-style
        // writers (acadrust 0.6.4) set it only on the cells the merge covers, whose span is 0.
        let merged = match (span(176), span(175)) {
            (Some(rs), Some(cs)) if rs >= 1 && cs >= 1 && (rs, cs) != (1, 1) => Some((rs, cs)),
            _ => None,
        };
        // The cell's own text height: 140 outside the value block (301 … 304), where it is a number.
        let mut in_value = false;
        let mut text_height = None;
        for x in cell {
            match x.code {
                301 => in_value = true,
                304 => in_value = false,
                140 if !in_value => text_height = Some(x.f64()).filter(|h| h.is_finite() && *h > 0.0 && *h < 1e9),
                _ => {}
            }
        }
        flat.push(TableCell { text, merged, text_height, ..TableCell::default() });
    }
    flat.resize(rows * cols, TableCell::default());
    let cells: Vec<Vec<TableCell>> = if cols == 0 { vec![Vec::new(); rows] } else { flat.chunks(cols).map(<[TableCell]>::to_vec).collect() };
    let x = crate::dxf_ext::xdata(tags, crate::dxf_ext::APP);
    let ours = x.iter().position(|t| t.code == 1000 && t.str() == "TABLE").map(|p| x.get(p + 1..).unwrap_or(&[]));
    let (title, header, text_height, style) = match ours {
        Some(o) => {
            let flags: Vec<i64> = o.iter().filter(|t| t.code == 1070).map(Tag::i64).collect();
            let h = o.iter().find(|t| t.code == 1040).map(Tag::f64).filter(|h| h.is_finite() && *h > 0.0).unwrap_or(0.18);
            let style = o.iter().find(|t| t.code == 1000).map(Tag::str).unwrap_or_else(|| "Standard".into());
            (flags.first().is_some_and(|v| *v != 0), flags.get(1).is_some_and(|v| *v != 0), h, style)
        }
        // Other writers: a first row merged across every column reads as a title.
        // Their text height is resolved to the table style's once the styles are read (`apply`).
        None => (cols > 1 && cells.first().and_then(|r| r.first()).and_then(|c| c.merged) == Some((1, cols as u32)), false, 0.0, "Standard".into()),
    };
    let mut t = Table { insert: T(tags).p(10), col_widths, row_heights, cells, style, text_height, title, header, ..Table::default() };
    crate::dxf_table::read_table_xdata(tags, &mut t);
    t
}

/// The plot style names of a file: the entries of the `ACAD_PLOTSTYLENAME` dictionary of the
/// named object dictionary (the first object), by placeholder handle.
pub(super) fn plot_style_names(secs: &[craft_dxf::SectionRef<'_>]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(objects) = secs.iter().find(|s| s.name == "OBJECTS") else { return out };
    let recs = record_slices(objects.tags);
    let entries = |tags: &[Tag]| {
        let mut v: Vec<(String, String)> = Vec::new();
        let mut name: Option<String> = None;
        for t in tags {
            match t.code {
                3 => name = Some(t.str()),
                350 | 360 => {
                    if let Some(n) = name.take() {
                        v.push((n, t.str().trim().to_ascii_uppercase()));
                    }
                }
                _ => {}
            }
        }
        v
    };
    let Some((_, root)) = recs.iter().find(|(k, _)| k == "DICTIONARY") else { return out };
    let Some((_, dict)) = entries(root).into_iter().find(|(n, _)| n.eq_ignore_ascii_case(crate::dxf_ext::PLOT_STYLE_NAMES_KEY)) else {
        return out;
    };
    let is_dict = |k: &str| k == "DICTIONARY" || k == "ACDBDICTIONARYWDFLT";
    let Some((_, tags)) = recs.iter().find(|(k, tg)| is_dict(k) && T(tg).s(5).is_some_and(|h| h.trim().eq_ignore_ascii_case(&dict))) else {
        return out;
    };
    for (n, h) in entries(tags).into_iter().take(crate::dxf_ext::MAX_PLOT_STYLE_NAMES) {
        if !n.trim().is_empty() {
            out.insert(h, n.chars().take(255).collect());
        }
    }
    out
}

/// The plot style an entity record names among its AcDbEntity groups: a named style (group 390,
/// its placeholder's handle) or ByBlock (group 380 = 1, AcDb::PlotStyleNameType).
pub(super) fn entity_plot_style(tags: &[Tag], rx: &Rx) -> Option<String> {
    let mut in_entity = false;
    let mut by_block = false;
    for (_, t) in outside_app(&entity_groups(tags)) {
        if t.code == 100 {
            if in_entity {
                break;
            }
            in_entity = t.str_ref() == Some("AcDbEntity");
        } else if in_entity {
            match t.code {
                390 => return rx.pstyles.get(&t.str_ref().unwrap_or_default().trim().to_ascii_uppercase()).cloned(),
                380 => by_block = t.i64() == 1,
                _ => {}
            }
        }
    }
    by_block.then(|| "ByBlock".to_string())
}

/// Dimension and leader overrides, associativity, table references: data of an entity record that
/// needs the file's handle maps.
pub(super) fn entity_extras(kind: &str, tags: &[Tag], h: Handle, k: &mut EntityKind, rx: &mut Rx) {
    match (kind, k) {
        // Its proxy graphics (a proxy's, or the picture another kept entity was saved with), with
        // the table indices resolved while the file's order is known.
        (_, EntityKind::Unknown(u)) => {
            u.graphics = cadcraft_doc::proxy_entities(&u.proxy_graphics_bytes(), &rx.proxy_tables, h);
        }
        ("DIMENSION", EntityKind::Dimension(dm)) => {
            dm.overrides = crate::dxf_ext::read_dstyle(tags, &rx.styles, &rx.brs, &rx.ltypes);
            crate::dxf_ext::restore_true_colors(tags, &mut dm.overrides);
            if dm.overrides.get("textInside") == Some(&serde_json::Value::Bool(true))
                && let Some(before) = crate::dxf_ext::read_text_inside_before(tags)
            {
                dm.overrides.insert(cadcraft_doc::Dimension::TEXT_INSIDE_BEFORE.into(), before);
            }
            dm.assoc = crate::dxf_ext::read_assoc(tags);
            if let Some(center) = crate::dxf_ext::read_arclen(tags) {
                dm.kind = DimKind::ArcLength;
                dm.p15 = center;
            }
            dm.marks = crate::dxf_ext::read_marks(tags);
            // Group 52: the extension lines' angle relative to the dimension line (DIMEDIT Oblique).
            let base = match dm.kind {
                DimKind::Linear { rotation } => Some(rotation),
                DimKind::Aligned => Some((dm.p14.xy() - dm.p13.xy()).angle()),
                _ => None,
            };
            if let (Some(base), Some(o)) = (base, T(tags).f(52).filter(|o| o.is_finite() && o.rem_euclid(180.0) != 0.0)) {
                dm.marks.oblique = Some(cadcraft_geom::norm_angle(base + o.to_radians()));
            }
        }
        // A leader carries the same `ACAD` DSTYLE overrides as a dimension (#3721).
        ("LEADER", EntityKind::Leader(l)) => {
            l.overrides = crate::dxf_ext::read_dstyle(tags, &rx.styles, &rx.brs, &rx.ltypes);
            crate::dxf_ext::restore_true_colors(tags, &mut l.overrides);
        }
        ("ACAD_TABLE", EntityKind::Table(_)) => {
            let t = T(tags);
            if let Some(b) = t.s(2) {
                rx.table_blocks.insert(b.to_ascii_uppercase());
                *rx.table_block_claims.entry(b.to_ascii_uppercase()).or_default() += 1;
            }
            let ours = crate::dxf_ext::xdata(tags, crate::dxf_ext::APP).iter().any(|t| t.code == 1000 && t.str() == "TABLE");
            if !ours {
                let style = t.s(342).map(|sh| sh.trim().to_ascii_uppercase()).unwrap_or_default();
                rx.table_style_fix.push((h, style, crate::dxf_table::rows_off(tags), crate::dxf_table::own_row_text_heights(tags)));
                if let (Some(b), Some(groups)) = (t.s(2), keepable_table_groups(tags)) {
                    let b = b.to_ascii_uppercase();
                    *rx.table_keep_blocks.entry(b.clone()).or_default() += 1;
                    rx.table_keep.push((h, b, groups));
                }
            }
        }
        // Keyed by the handle the entity was given, so an IMAGE whose repeated handle was
        // reassigned still finds its own IMAGEDEF.
        ("IMAGE", EntityKind::Image(_)) => {
            if let Some(def) = tags.iter().find(|t| t.code == 340) {
                rx.image_defs.insert(h, def.str().trim().to_ascii_uppercase());
            }
        }
        ("INSERT", EntityKind::Insert(ins)) => {
            rx.inserted.insert(ins.block.to_ascii_uppercase());
        }
        ("MULTILEADER" | "MLEADER", EntityKind::MLeader(m)) => {
            let pending = crate::dxf_mleader::resolve(tags, m, &rx.styles, &rx.brs);
            // Groups the model lacks are not kept beside it: the entity is written from the model.
            if pending.cut
                && let Some(records) = rx.records_of.as_mut()
            {
                records.remove(&h);
            }
            if let Some(b) = &m.block {
                rx.inserted.insert(b.block.to_ascii_uppercase());
            }
            rx.mleader_fix.push((h, pending));
        }
        // The frozen layers: the LAYER handles of group 331 (341 in DXF 2000), outside `102 {…}`
        // application groups, then the names in CADCraft's VPFROZEN xdata, which holds those
        // without one; each layer once.
        ("VIEWPORT", EntityKind::Viewport(v)) => {
            let mut app_group = false;
            let handles = tags.iter().take_while(|t| t.code < 1000).filter(|t| {
                if t.code == 102 {
                    app_group = t.str().starts_with('{');
                }
                !app_group && (t.code == 331 || t.code == 341)
            });
            let named = handles.filter_map(|t| rx.layers.get(&t.str().trim().to_ascii_uppercase()));
            let mut seen = std::collections::HashSet::new();
            v.frozen_layers = named.chain(&v.frozen_layers).filter(|n| seen.insert(n.to_ascii_uppercase())).cloned().collect();
            // The named and base UCS, by name: groups 345 and 346, else CADCraft's xdata (which a
            // DWG keeps when they are dropped). A name that isn't in the UCS table: none.
            if let Some(u) = &mut v.ucs {
                let t = T(viewport_groups(tags));
                let by_handle = |code: i32| t.s(code).and_then(|h| rx.ucss.get(&h.trim().to_ascii_uppercase()).cloned());
                let (xn, xb) = crate::dxf_ext::read_ucs_names(tags);
                let known = |n: Option<String>| n.and_then(|n| rx.ucs_names.get(&n.to_ascii_uppercase()).cloned());
                u.named = by_handle(345).or_else(|| known(xn));
                u.base = by_handle(346).or_else(|| known(xb));
            }
        }
        _ => {}
    }
}

/// Parse a run of entity records (ENTITIES section or a block's body) into entities. Records that
/// can't be placed are counted in `skipped`.
/// The entity of a POLYLINE, with its mesh faces (advancing `i` past its VERTEX records). `None`
/// for a mesh without faces.
/// `keep_going(i)` is asked every [`super::Rx::RECORDS_PER_CHECK`] records whether to read on: a
/// cancelled read answers no, and the record left at `i` stops the caller's next check.
pub(super) fn polyline_entity(
    recs: &[(String, &[Tag])],
    i: &mut usize,
    t: &T,
    keep_going: &dyn Fn(usize) -> bool,
) -> Option<(Common, EntityKind, Vec<EntityKind>)> {
    let flags = t.i(70).unwrap_or(0);
    let mut pts: Vec<(Vec3, f64, f64, f64)> = Vec::new();
    // Polyface face records (VERTEX 70 bit 128 without 64): vertex indices 71–74.
    let mut faces: Vec<[i64; 4]> = Vec::new();
    let mut next_check = *i + super::Rx::RECORDS_PER_CHECK;
    while let Some((k2, t2)) = recs.get(*i) {
        if *i >= next_check {
            if !keep_going(*i) {
                break;
            }
            next_check = *i + super::Rx::RECORDS_PER_CHECK;
        }
        if k2 == "VERTEX" {
            let tt = T(t2);
            let vflags = tt.i(70).unwrap_or(0);
            if vflags & 128 != 0 && vflags & 64 == 0 {
                faces.push([71, 72, 73, 74].map(|c| tt.i(c).unwrap_or(0)));
            } else if vflags & 16 == 0 {
                pts.push((tt.p(10), tt.fd(42, 0.0), tt.fd(40, 0.0), tt.fd(41, 0.0)));
            }
            *i += 1;
        } else {
            if k2 == "SEQEND" {
                *i += 1;
            }
            break;
        }
    }
    let mut c = common(t);
    let mut extra: Vec<EntityKind> = Vec::new();
    let k = if flags & 64 != 0 {
        // Face records that name a missing vertex (or fewer than three) are dropped: they draw
        // nothing and would be written back broken. A mesh left with no face is skipped.
        let mut mesh = PolyfaceMesh { vertices: pts.iter().map(|p| p.0).collect(), faces: Vec::new() };
        let kept = faces.iter().map(|f| f.map(|ix| i32::try_from(ix).unwrap_or(i32::MAX))).filter(|f| mesh.face3d(f).is_some()).collect();
        mesh.faces = kept;
        if mesh.faces.is_empty() {
            return None;
        }
        EntityKind::PolyfaceMesh(mesh)
    } else if flags & 16 != 0 {
        // Polygon meshes become 3D faces; the first takes the polyline's place.
        let verts: Vec<Vec3> = pts.iter().map(|p| p.0).collect();
        let mut fs = mesh_faces(&verts, t, flags).into_iter().map(EntityKind::Face3d);
        let first = fs.next()?;
        extra.extend(fs);
        first
    } else if flags & 8 != 0 {
        EntityKind::Polyline3d(Polyline3d { points: pts.iter().map(|p| p.0).collect(), closed: flags & 1 != 0 })
    } else {
        // A 2D polyline's vertices are in its OCS, at the elevation of the POLYLINE's own point:
        // in a tilted plane drawn as seen from above like LWPOLYLINE, else mirrored like it.
        let closed = flags & 1 != 0;
        let mut vertices: Vec<PolyVertex> = pts.iter().map(|p| PolyVertex { p: p.0.xy(), bulge: p.1, start_width: p.2, end_width: p.3 }).collect();
        let mut elevation = t.p(10).z;
        if tilted(c.extrusion, || run_points(&vertices, elevation, closed)) {
            (vertices, elevation) = plan_of_tilted(c.extrusion, elevation, &vertices, closed);
            thickness_along_z(&mut c);
            c.extrusion = Vec3::Z;
        } else if c.extrusion.z < 0.0 {
            for v in &mut vertices {
                v.p.x = -v.p.x;
                v.bulge = -v.bulge;
            }
        }
        EntityKind::LwPolyline(LwPolyline {
            vertices,
            closed,
            const_width: t.fd(40, 0.0).min(t.fd(41, 0.0)).max(0.0),
            elevation,
            plinegen: flags & 128 != 0,
        })
    };
    Some((c, k, extra))
}

/// The block reference the `AcDbBlockReference` groups `t` give an entity with `c`'s extrusion.
pub(super) fn block_reference(t: &T, c: &Common) -> Insert {
    // A mirrored block reference comes with extrusion (0,0,-1): its insertion point, scale,
    // rotation and column spacing are in that OCS, where x runs the other way. In the WCS that
    // is the mirrored point, a negative x scale, the opposite rotation and a negative column
    // spacing. Noise of up to 1e-3 in the extrusion's x/y moves the projection by ~1e-7 of the
    // size, so it still counts as mirrored. A truly tilted extrusion (block plane not parallel
    // to XY) needs the full 3D block transform, which Insert cannot hold; it is left as read,
    // and so are its ATTRIBs facing up (`reference_left_tilted`).
    let n = c.extrusion;
    let mirrored = mirrored_reference(n);
    let mut p = t.p(10);
    let mut scale = Vec3::new(t.fd(41, 1.0), t.fd(42, 1.0), t.fd(43, 1.0));
    let mut rotation = t.fd(50, 0.0).to_radians();
    let mut col_spacing = t.fd(44, 0.0);
    if mirrored {
        p = ocs(c, p);
        scale.x = -scale.x;
        rotation = -rotation;
        col_spacing = -col_spacing;
    }
    Insert {
        block: t.s(2).unwrap_or_default(),
        insert: p,
        scale,
        rotation,
        attribs: Vec::new(),
        cols: t.i(70).unwrap_or(1).clamp(1, 10_000) as u32,
        rows: t.i(71).unwrap_or(1).clamp(1, 10_000) as u32,
        col_spacing,
        row_spacing: t.fd(45, 0.0),
        clip: None,
    }
}

/// Whether a block reference with extrusion `n` is mirrored: (0,0,-1), up to noise of 1e-3 in x and
/// y. The INSERT arm maps such a reference's point, scale, rotation and column spacing.
fn mirrored_reference(n: Vec3) -> bool {
    n.z < 0.0 && n.x.hypot(n.y) <= 1e-3 * n.z.abs()
}

/// Whether a block reference with extrusion `n` is read as is although its plane is tilted: the
/// INSERT arm maps only a mirrored one, since `Insert` cannot hold the 3D transform, so its block is
/// drawn at the OCS point read. Its ATTRIBs facing up are then left as read too: mapped on their
/// own they would leave the block they belong to. (One facing down is mirrored by `text_from`, as
/// before.)
pub(super) fn reference_left_tilted(n: Vec3) -> bool {
    let unit = n.normalized();
    !mirrored_reference(n) && (unit.x.abs() >= 1e-12 || unit.y.abs() >= 1e-12)
}

/// The ATTRIB records after an INSERT, advancing `i` past them and their SEQEND. Those of a
/// reference read as is in its tilted plane (`left_tilted`, [`reference_left_tilted`]) stay as
/// read with it.
/// `keep_going` as for [`polyline_entity`].
pub(super) fn insert_attribs(recs: &[(String, &[Tag])], i: &mut usize, left_tilted: bool, keep_going: &dyn Fn(usize) -> bool) -> Vec<Attrib> {
    let mut attribs = Vec::new();
    let mut next_check = *i + super::Rx::RECORDS_PER_CHECK;
    while let Some((k2, t2)) = recs.get(*i) {
        if *i >= next_check {
            if !keep_going(*i) {
                break;
            }
            next_check = *i + super::Rx::RECORDS_PER_CHECK;
        }
        if k2 == "ATTRIB" {
            let tt = T(t2);
            // A multiline attribute has its text as embedded MTEXT after its own groups.
            let (own, embedded) = split_embedded(t2);
            let multiline = multiline_attrib(embedded, &common(&tt));
            let text_groups = attrib_text_groups(own, multiline.is_some());
            let own = T(own);
            let mut text = text_from(&T(&text_groups), true);
            // An ATTRIB keeps no plane of its own: one in a tilted plane is drawn as seen from above,
            // unless its reference is left in its own tilted plane.
            if !left_tilted {
                flatten_tilted(&mut text, &own);
            }
            if let Some(m) = &multiline {
                text.value.clone_from(&m.read_as);
            }
            attribs.push(Attrib {
                tag: own.s(2).unwrap_or_default(),
                text,
                invisible: own.i(70).unwrap_or(0) & 1 != 0,
                constant: own.i(70).unwrap_or(0) & 2 != 0,
                prompt: String::new(),
                props: attrib_props(&tt),
                multiline,
                // Hidden (group 60) with its definition by a visibility state.
                modes: AttribModes { hidden: first_outside_app(own.0, 60).map_or(0, Tag::i64) & 1 != 0, ..attrib_modes(own.0) },
            });
            *i += 1;
        } else {
            if k2 == "SEQEND" {
                *i += 1;
            }
            break;
        }
    }
    attribs
}

/// Quads of an M×N polygon mesh (71/72, or the smoothed 73/74 when the vertex count matches
/// those), closed in M by bit 1 and in N by bit 32. Vertices run row by row.
fn mesh_faces(verts: &[Vec3], t: &T, flags: i64) -> Vec<Face3d> {
    let dims = |a: i32, b: i32| Some((usize::try_from(t.i(a)?).ok()?, usize::try_from(t.i(b)?).ok()?));
    let fits = |(m, n): (usize, usize)| m >= 2 && n >= 2 && m.checked_mul(n).is_some_and(|mn| mn <= verts.len());
    let exact = |(m, n): (usize, usize)| fits((m, n)) && m * n == verts.len();
    let Some((m, n)) = [dims(71, 72), dims(73, 74)].into_iter().flatten().find(|d| exact(*d)).or_else(|| dims(71, 72).filter(|d| fits(*d))) else {
        return Vec::new();
    };
    let at = |i: usize, j: usize| verts.get((i % m) * n + j % n).copied();
    let rows = if flags & 1 != 0 { m } else { m - 1 };
    let cols = if flags & 32 != 0 { n } else { n - 1 };
    let mut out = Vec::new();
    for i in 0..rows {
        for j in 0..cols {
            if let (Some(a), Some(b), Some(c), Some(d)) = (at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)) {
                out.push(Face3d { corners: [a, b, c, d], hidden_edges: 0 });
            }
        }
    }
    out
}

/// A HELIX (DXF Reference): the axis base point, start point, axis, radius, turns, turn height,
/// handedness and constraint after the AcDbHelix marker; the top radius is how far the end of its
/// spline (AcDbSpline: the last control point, else fit point) lies from the axis.
fn helix(tags: &[Tag]) -> Helix {
    let hs = tags.iter().position(|t| t.code == 100 && t.str() == "AcDbHelix").unwrap_or(tags.len());
    let ss = tags.iter().position(|t| t.code == 100 && t.str() == "AcDbSpline").unwrap_or(0).min(hs);
    let spline = tags.get(ss..hs).unwrap_or(&[]);
    let t = T(tags.get(hs..).unwrap_or(&[]));
    // The last point of the spline (3D) with group `code`.
    let last = |code: i32| {
        let i = spline.iter().rposition(|g| g.code == code)?;
        let f = |c: i32| spline.get(i..).and_then(|r| r.iter().find(|g| g.code == c)).map(Tag::f64).unwrap_or(0.0);
        Some(Vec3::new(f(code), f(code + 10), f(code + 20)))
    };
    let center = t.p(10);
    let start = t.p(11);
    let axis = t.p(12);
    let axis = if axis.is_finite() && axis.len() > 1e-12 { axis.normalized() } else { Vec3::Z };
    // Distance from the axis.
    let radius = |p: Vec3| {
        let v = Vec3::new(p.x - center.x, p.y - center.y, p.z - center.z);
        let along = v.dot(axis);
        Vec3::new(v.x - axis.x * along, v.y - axis.y * along, v.z - axis.z * along).len()
    };
    let base_radius = t.f(40).filter(|r| r.is_finite() && *r >= 0.0).unwrap_or_else(|| radius(start));
    let turns = t.fd(41, 1.0);
    let end = last(10).or_else(|| last(11));
    let height = match (t.f(42), end) {
        (Some(th), _) if th.is_finite() => th * turns,
        (_, Some(e)) => e.z - center.z,
        _ => 0.0,
    };
    Helix {
        center,
        base_radius,
        top_radius: end.map(radius).unwrap_or(base_radius),
        height,
        turns,
        start_angle: center.xy().angle_to(start.xy()),
        ccw: t.i(290).unwrap_or(1) != 0,
        constrain: HelixConstrain::from_dxf(t.i(280).unwrap_or(2)),
    }
    .sanitized()
}

/// A polyline drawn as seen from above gets the normal +Z: its thickness keeps the side of Z it
/// extruded toward, which the normal it is losing said.
fn thickness_along_z(c: &mut Common) {
    if c.extrusion.z < 0.0 {
        c.thickness = -c.thickness;
    }
}
