//! Entities: the graphical objects of a drawing.

use cadcraft_color::Color;
use cadcraft_geom::{
    Arc as GArc, Bounds2, Circle as GCircle, Ellipse as GEllipse, Line as GLine, Mat3, PolyVertex, Polyline, Segment, Spline as GSpline, Vec2, Vec3,
};
use serde::{Deserialize, Serialize};

mod mline;
pub use mline::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub handle: Handle,
    #[serde(default)]
    pub common: Common,
    pub kind: EntityKind,
}

impl Entity {
    pub fn new(handle: Handle, kind: EntityKind) -> Self {
        Entity { handle, common: Common::default(), kind }
    }

    /// Move the object by `m` with what its properties keep in drawing coordinates
    /// ([`Common::transform`]), which stays with an object that stays where it is.
    pub fn transform(&mut self, m: &Mat3) {
        if self.kind.try_transform(m) {
            self.common.transform(m);
        }
    }
}
fn one() -> f64 {
    1.0
}
fn standard() -> String {
    "Standard".into()
}

mod helix;
pub use helix::*;
fn yes() -> bool {
    true
}
mod region;
pub use region::*;

mod block;
mod common;
mod curves;
mod dim;
mod fill;
mod hyperlink;
mod layout;
mod proxy;
mod text;
mod wipeout;
mod xdata;

pub use hyperlink::{HYPERLINK_APP, Hyperlink, check_hyperlink_text, hyperlink_in, set_hyperlink_in};
pub use xdata::{
    MAX_XDATA_APP_NAME, MAX_XDATA_CHUNK, MAX_XDATA_GROUPS, MAX_XDATA_STRING, RESERVED_XDATA_APPS, XdataError, check_xdata_app_name,
    check_xdata_groups, is_model_xdata, is_model_xdata_app, is_reserved_xdata_app, is_xdata_group, place_xdata_heights, set_xdata_app,
    transform_xdata, transform_xdata_back, xdata_apps, xdata_of,
};

pub use block::{Attrib, AttribModes, AttribProps, Insert, MultilineAttrib, TagKey, mtext_literal};
pub use common::{Common, Handle, IMAGE_LOCK_APP, IMAGE_LOCK_PAYLOAD, Lineweight, RawTag, Transparency, xdata_locks_position};
pub use curves::{Arc, Circle, Ellipse, Face3d, Line, LwPolyline, Point, PolyfaceMesh, Polyline3d, RayLine, Solid};
pub use dim::{AssocSnap, DimAssoc, DimBreak, DimKind, DimMarks, Dimension, Inspection, JoggedRadius, Leader, MLeader};
pub use fill::{Gradient, Hatch, HatchLoop};
pub use layout::{Image, KeptTable, Table, TableCell, Viewport, ViewportUcs};
pub use proxy::{ProxyTables, TableOrder, proxy_entities};
pub use text::{HAlign, MText, MTextBackground, MTextColumnType, MTextColumns, Text, VAlign};
pub use wipeout::Wipeout;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unknown {
    pub dxf_type: String,
    pub tags: Vec<RawTag>,
    /// What an ACAD_PROXY_ENTITY draws: its proxy graphics as read-only entities, made when the
    /// drawing is read (the graphics refer to table rows by their place in the file). Drawn and
    /// measured like block contents; saving writes `tags` unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub graphics: Vec<Entity>,
}

impl Unknown {
    /// Whether this is an OLE2FRAME (the type name is matched without regard to case).
    pub fn is_ole_frame(&self) -> bool {
        self.dxf_type.eq_ignore_ascii_case("OLE2FRAME")
    }
}

/// The grips of a picture: its four corners (lower left, lower right, upper right, upper left),
/// which resize it, and its centre, which moves it.
fn picture_grips(corners: [Vec2; 4]) -> Vec<Vec2> {
    let [a, _, c, _] = corners;
    let mut g = corners.to_vec();
    g.push(a.mid(c));
    g
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum EntityKind {
    Line(Line),
    Point(Point),
    Circle(Circle),
    Arc(Arc),
    Ellipse(Ellipse),
    LwPolyline(LwPolyline),
    Polyline3d(Polyline3d),
    Spline(GSpline),
    Helix(Helix),
    Ray(RayLine),
    XLine(RayLine),
    Text(Text),
    MText(MText),
    AttDef(Attrib),
    Insert(Insert),
    Dimension(Dimension),
    MLine(MLine),
    Leader(Leader),
    MLeader(MLeader),
    Hatch(Hatch),
    Solid(Solid),
    Trace(Solid),
    Face3d(Face3d),
    PolyfaceMesh(PolyfaceMesh),
    Region(Region),
    Viewport(Viewport),
    Image(Image),
    Wipeout(Wipeout),
    Table(Table),
    Tolerance(crate::Tolerance),
    Unknown(Unknown),
}

/// A primitive the entity decomposes into, for snapping, selection, trimming and rendering.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    Seg(Segment),
    Circle(GCircle),
    Ellipse(GEllipse),
    Spline(GSpline),
    Point(Vec2),
    /// An infinite line (`ray == false`) or a ray from `base` along `dir`.
    Infinite {
        base: Vec2,
        dir: Vec2,
        ray: bool,
    },
    /// A filled polygon (solids, wide polylines, hatch fill) — the outline is also selectable.
    Fill(Vec<Vec2>),
}

impl EntityKind {
    /// AutoCAD's object type name as shown in the Properties palette.
    pub fn type_name(&self) -> &'static str {
        match self {
            EntityKind::Line(_) => "Line",
            EntityKind::Point(_) => "Point",
            EntityKind::Circle(_) => "Circle",
            EntityKind::Arc(_) => "Arc",
            EntityKind::Ellipse(_) => "Ellipse",
            EntityKind::LwPolyline(_) => "Polyline",
            EntityKind::Polyline3d(_) => "3D Polyline",
            EntityKind::Spline(_) => "Spline",
            EntityKind::Helix(_) => "Helix",
            EntityKind::Ray(_) => "Ray",
            EntityKind::XLine(_) => "Xline",
            EntityKind::Text(_) => "Text",
            EntityKind::MText(_) => "MText",
            EntityKind::AttDef(_) => "Attribute Definition",
            EntityKind::Insert(_) => "Block Reference",
            EntityKind::Dimension(_) => "Dimension",
            EntityKind::MLine(_) => "MLine",
            EntityKind::Leader(_) => "Leader",
            EntityKind::MLeader(_) => "Multileader",
            EntityKind::Hatch(_) => "Hatch",
            EntityKind::Solid(_) => "2D Solid",
            EntityKind::Trace(_) => "Trace",
            EntityKind::Face3d(_) => "3D Face",
            EntityKind::PolyfaceMesh(_) => "Polyface Mesh",
            EntityKind::Region(_) => "Region",
            EntityKind::Viewport(_) => "Viewport",
            EntityKind::Image(_) => "Raster Image",
            EntityKind::Wipeout(_) => "Wipeout",
            EntityKind::Table(_) => "Table",
            EntityKind::Tolerance(_) => "Tolerance",
            EntityKind::Unknown(_) => "Proxy",
        }
    }
    /// DXF entity type name.
    pub fn dxf_name(&self) -> &str {
        match self {
            EntityKind::Line(_) => "LINE",
            EntityKind::Point(_) => "POINT",
            EntityKind::Circle(_) => "CIRCLE",
            EntityKind::Arc(_) => "ARC",
            EntityKind::Ellipse(_) => "ELLIPSE",
            EntityKind::LwPolyline(_) => "LWPOLYLINE",
            EntityKind::Polyline3d(_) => "POLYLINE",
            EntityKind::Spline(_) => "SPLINE",
            EntityKind::Helix(_) => "HELIX",
            EntityKind::Ray(_) => "RAY",
            EntityKind::XLine(_) => "XLINE",
            EntityKind::Text(_) => "TEXT",
            EntityKind::MText(_) => "MTEXT",
            EntityKind::AttDef(_) => "ATTDEF",
            EntityKind::Insert(_) => "INSERT",
            EntityKind::Dimension(_) => "DIMENSION",
            EntityKind::MLine(_) => "MLINE",
            EntityKind::Leader(_) => "LEADER",
            EntityKind::MLeader(_) => "MULTILEADER",
            EntityKind::Hatch(_) => "HATCH",
            EntityKind::Solid(_) => "SOLID",
            EntityKind::Trace(_) => "TRACE",
            EntityKind::Face3d(_) => "3DFACE",
            EntityKind::PolyfaceMesh(_) => "POLYLINE",
            EntityKind::Region(_) => "REGION",
            EntityKind::Viewport(_) => "VIEWPORT",
            EntityKind::Image(_) => "IMAGE",
            EntityKind::Wipeout(_) => "WIPEOUT",
            EntityKind::Table(_) => "ACAD_TABLE",
            EntityKind::Tolerance(_) => "TOLERANCE",
            EntityKind::Unknown(u) => u.dxf_type.as_str(),
        }
    }

    /// Geometric primitives in WCS (2D projection). Text/blocks/dimensions return their
    /// insertion points only; their full geometry comes from the renderer's expansion.
    pub fn prims(&self) -> Vec<Prim> {
        match self {
            EntityKind::Line(l) => vec![Prim::Seg(Segment::Line(GLine::new(l.a.xy(), l.b.xy())))],
            EntityKind::Point(p) => vec![Prim::Point(p.p.xy())],
            EntityKind::Circle(c) => vec![Prim::Circle(GCircle::new(c.center.xy(), c.radius))],
            EntityKind::Arc(a) => vec![Prim::Seg(Segment::Arc { arc: GArc::new(a.center.xy(), a.radius, a.start, a.end), ccw: true })],
            EntityKind::Ellipse(e) => {
                vec![Prim::Ellipse(GEllipse { center: e.center.xy(), major: e.major.xy(), ratio: e.ratio, start: e.start, end: e.end })]
            }
            EntityKind::LwPolyline(p) => {
                let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
                pl.segments().into_iter().map(Prim::Seg).collect()
            }
            EntityKind::Polyline3d(p) => {
                let mut v: Vec<Prim> =
                    p.points.windows(2).filter_map(|w| Some(Prim::Seg(Segment::Line(GLine::new(w.first()?.xy(), w.get(1)?.xy()))))).collect();
                if p.closed
                    && let (Some(a), Some(b)) = (p.points.last(), p.points.first())
                {
                    v.push(Prim::Seg(Segment::Line(GLine::new(a.xy(), b.xy()))));
                }
                v
            }
            EntityKind::Spline(s) => vec![Prim::Spline(s.clone())],
            EntityKind::Helix(h) => vec![Prim::Spline(h.spline())],
            EntityKind::Ray(r) => vec![Prim::Infinite { base: r.base.xy(), dir: r.dir.xy().normalized(), ray: true }],
            EntityKind::XLine(r) => vec![Prim::Infinite { base: r.base.xy(), dir: r.dir.xy().normalized(), ray: false }],
            EntityKind::Solid(s) | EntityKind::Trace(s) => {
                let c = &s.corners;
                vec![Prim::Fill(vec![c[0].xy(), c[1].xy(), c[3].xy(), c[2].xy()])]
            }
            EntityKind::Face3d(f) => f.visible_edges().into_iter().map(|(a, b)| Prim::Seg(Segment::Line(GLine::new(a.xy(), b.xy())))).collect(),
            // Each face's visible edges (an edge flagged hidden, by a negative index, isn't drawn).
            EntityKind::PolyfaceMesh(m) => {
                m.faces3d().iter().flat_map(Face3d::visible_edges).map(|(a, b)| Prim::Seg(Segment::Line(GLine::new(a.xy(), b.xy())))).collect()
            }
            EntityKind::Region(r) => r.segments().into_iter().map(Prim::Seg).collect(),
            EntityKind::Hatch(h) => {
                h.loops.iter().flat_map(|l| Polyline { vertices: l.vertices.clone(), closed: true }.segments()).map(Prim::Seg).collect()
            }
            EntityKind::Wipeout(w) => {
                w.closed_boundary().windows(2).filter_map(|w| Some(Prim::Seg(Segment::Line(GLine::new(*w.first()?, *w.get(1)?))))).collect()
            }
            EntityKind::Viewport(v) => {
                let c = v.center.xy();
                let h = Vec2::new(v.width / 2.0, v.height / 2.0);
                let b = Bounds2::new(c - h, c + h).corners();
                (0..4).map(|i| Prim::Seg(Segment::Line(GLine::new(b[i], b[(i + 1) % 4])))).collect()
            }
            EntityKind::Leader(l) => {
                l.vertices.windows(2).filter_map(|w| Some(Prim::Seg(Segment::Line(GLine::new(w.first()?.xy(), w.get(1)?.xy()))))).collect()
            }
            EntityKind::Text(t) => vec![Prim::Point(t.insert.xy())],
            EntityKind::MText(t) => vec![Prim::Point(t.insert.xy())],
            EntityKind::AttDef(a) => vec![Prim::Point(a.text.insert.xy())],
            EntityKind::Insert(i) => vec![Prim::Point(i.insert.xy())],
            EntityKind::Dimension(d) => vec![Prim::Point(d.defpt.xy())],
            EntityKind::MLine(m) => m.segments().into_iter().map(Prim::Seg).collect(),
            EntityKind::MLeader(m) => m
                .leaders
                .iter()
                .flat_map(|l| l.windows(2).filter_map(|w| Some(Prim::Seg(Segment::Line(GLine::new(w.first()?.xy(), w.get(1)?.xy()))))))
                .chain(m.block.iter().map(|b| Prim::Point(b.insert.xy())))
                .collect(),
            EntityKind::Image(i) => vec![Prim::Point(i.insert.xy())],
            EntityKind::Table(t) => vec![Prim::Point(t.insert.xy())],
            EntityKind::Tolerance(t) => vec![Prim::Point(t.insert.xy())],
            // What its proxy graphics draw, so a proxy can be picked and snapped to. A filled
            // shape's hatch is left out: its outline is drawn too, and the hatch's sides (72 for an
            // ellipse) would offer snaps inside it.
            EntityKind::Unknown(u) => u.graphics.iter().filter(|g| !matches!(g.kind, EntityKind::Hatch(_))).flat_map(|g| g.kind.prims()).collect(),
        }
    }

    /// Apply a 2D affine transform (move/rotate/uniform scale/mirror). Non-uniform scale turns
    /// circles into ellipses only where the kind supports it; otherwise radii use the mean scale.
    pub fn transform(&mut self, m: &Mat3) {
        let t3 = |p: &mut Vec3| {
            let q = m.apply(p.xy());
            p.x = q.x;
            p.y = q.y;
        };
        let s = m.scale_factor();
        let rot = m.rotation();
        let mirror = m.is_mirroring();
        match self {
            EntityKind::Line(l) => {
                t3(&mut l.a);
                t3(&mut l.b);
            }
            EntityKind::Point(p) => t3(&mut p.p),
            EntityKind::Circle(c) => {
                t3(&mut c.center);
                c.radius *= s;
            }
            EntityKind::Arc(a) => {
                let sp = m.apply(Vec2::polar(a.center.xy(), a.radius, a.start));
                let ep = m.apply(Vec2::polar(a.center.xy(), a.radius, a.end));
                t3(&mut a.center);
                a.radius *= s;
                let c = a.center.xy();
                if mirror {
                    a.start = c.angle_to(ep);
                    a.end = c.angle_to(sp);
                } else {
                    a.start = c.angle_to(sp);
                    a.end = c.angle_to(ep);
                }
            }
            EntityKind::Ellipse(e) => {
                let sp = m.apply(e.center.xy() + e.major.xy() * e.start.cos() + e.major.xy().perp() * (e.ratio * e.start.sin()));
                let ep = m.apply(e.center.xy() + e.major.xy() * e.end.cos() + e.major.xy().perp() * (e.ratio * e.end.sin()));
                t3(&mut e.center);
                let mj = m.apply_vec(e.major.xy());
                e.major = mj.to3(0.0);
                let full = (cadcraft_geom::ccw_sweep(e.start, e.end) - cadcraft_geom::TAU).abs() < 1e-9;
                if !full {
                    let ge = GEllipse { center: e.center.xy(), major: mj, ratio: e.ratio, start: 0.0, end: cadcraft_geom::TAU };
                    let (ps, pe) = (ge.param_of(sp), ge.param_of(ep));
                    if mirror {
                        e.start = pe;
                        e.end = ps;
                    } else {
                        e.start = ps;
                        e.end = pe;
                    }
                }
            }
            EntityKind::LwPolyline(p) => {
                for v in &mut p.vertices {
                    v.p = m.apply(v.p);
                    v.start_width *= s;
                    v.end_width *= s;
                    if mirror {
                        v.bulge = -v.bulge;
                    }
                }
                p.const_width *= s;
            }
            EntityKind::Polyline3d(p) => p.points.iter_mut().for_each(t3),
            EntityKind::Spline(sp) => sp.transform(m),
            EntityKind::Helix(h) => {
                let sp = m.apply(h.start_point().xy());
                t3(&mut h.center);
                h.base_radius *= s;
                h.top_radius *= s;
                h.height *= s;
                h.start_angle = h.center.xy().angle_to(sp);
                // Mirrored, the twist turns the other way.
                h.ccw ^= mirror;
            }
            EntityKind::Ray(r) | EntityKind::XLine(r) => {
                t3(&mut r.base);
                // A move keeps the direction as it is; otherwise its Z takes the scale, so the slope stays.
                if (m.a, m.b, m.c, m.d) != (1.0, 0.0, 0.0, 1.0) {
                    r.dir = m.apply_vec(r.dir.xy()).to3(r.dir.z * s).normalized();
                }
            }
            EntityKind::Text(t) => transform_text(t, m, s, rot, mirror),
            EntityKind::AttDef(a) => {
                transform_text(&mut a.text, m, s, rot, mirror);
                a.transform_multiline(m);
            }
            EntityKind::MText(t) => {
                t3(&mut t.insert);
                t.height *= s;
                t.width *= s;
                if let Some(c) = &mut t.columns {
                    c.scale(s);
                }
                // Reflected, the text takes its mirrored direction, as the contents of a block do.
                // MIRROR itself keeps the angle (`mirror_kind`).
                t.rotation = reflected_rotation(t.rotation, rot, mirror);
            }
            EntityKind::Insert(i) => transform_insert(i, m, s, rot, mirror),
            EntityKind::Dimension(d) => {
                for p in [&mut d.defpt, &mut d.text_mid, &mut d.p13, &mut d.p14, &mut d.p15, &mut d.p16] {
                    t3(p);
                }
                if let DimKind::Linear { rotation } = &mut d.kind {
                    // A mirror reflects the dimension line's direction about the mirror line:
                    // `rot` is twice the mirror line's angle, so `a` lands at `rot - a`.
                    *rotation = cadcraft_geom::norm_angle(if mirror { rot - *rotation } else { *rotation + rot });
                }
                d.kind.transform_ordinate_axis(m);
                d.marks.transform(&t3, rot, s, mirror);
                d.block = None;
            }
            EntityKind::MLine(ml) => {
                ml.vertices.iter_mut().for_each(|v| t3(&mut v.p));
                ml.vertices.iter_mut().flat_map(|v| v.cuts.iter_mut()).for_each(|c| (c.start, c.end) = (c.start * s, c.end * s));
                // Mirrored, the elements change sides.
                ml.scale *= if mirror { -s } else { s };
            }
            EntityKind::Leader(l) => l.vertices.iter_mut().for_each(t3),
            EntityKind::MLeader(ml) => {
                for l in &mut ml.leaders {
                    l.iter_mut().for_each(t3);
                }
                t3(&mut ml.landing);
                // Scaled whole, as AutoCAD scales it: the arrowhead and dogleg with the text.
                ml.arrow_size *= s;
                ml.dogleg *= s;
                if let Some(t) = &mut ml.text {
                    t3(&mut t.insert);
                    t.height *= s;
                    t.width *= s;
                    if let Some(c) = &mut t.columns {
                        c.scale(s);
                    }
                }
                if let Some(b) = &mut ml.block {
                    // Transformed exactly like a block reference.
                    let mut k = EntityKind::Insert(b.clone());
                    k.transform(m);
                    if let EntityKind::Insert(nb) = k {
                        *b = nb;
                    }
                }
            }
            EntityKind::Hatch(h) => {
                for l in &mut h.loops {
                    for v in &mut l.vertices {
                        v.p = m.apply(v.p);
                        if mirror {
                            v.bulge = -v.bulge;
                        }
                    }
                }
                h.scale *= s;
                // A rotation turns a direction; a mirror reflects it about the mirror line
                // (`rot` is twice that line's angle), so a reflection maps `a` to `rot - a`.
                let turned = |a: f64| if mirror { rot - a } else { a + rot };
                h.angle = cadcraft_geom::norm_angle(turned(h.angle));
                // The gradient fill's direction is its own angle: it follows the hatch, reflecting
                // its highlight side when mirrored so radial shapes stay on the mirrored side.
                if let Some(g) = &mut h.gradient {
                    g.angle = if mirror { g.mirrored_angle(rot) } else { cadcraft_geom::norm_angle(g.angle + rot) };
                }
                // A file-defined line family turns with the hatch by itself, as its angle and
                // offset are kept from the hatch's. A mirror reflects each family in the hatch's
                // own frame, then: its angle is negated, and the y part of its base point and
                // offset with it, whatever the mirror line, as the hatch's angle carries the
                // reflection of the frame.
                if mirror {
                    for l in &mut h.pattern_lines {
                        l.angle = -l.angle;
                        l.origin.1 = -l.origin.1;
                        l.delta.1 = -l.delta.1;
                    }
                }
                h.origin = m.apply(h.origin);
            }
            EntityKind::Solid(so) | EntityKind::Trace(so) => so.corners.iter_mut().for_each(t3),
            EntityKind::Face3d(f) => f.corners.iter_mut().for_each(t3),
            EntityKind::PolyfaceMesh(pm) => pm.vertices.iter_mut().for_each(t3),
            EntityKind::Region(r) => {
                for v in r.loops.iter_mut().flat_map(|l| l.vertices.iter_mut()) {
                    v.p = m.apply(v.p);
                    if mirror {
                        v.bulge = -v.bulge;
                    }
                }
            }
            EntityKind::Viewport(v) => {
                t3(&mut v.center);
                v.width *= s;
                v.height *= s;
            }
            EntityKind::Image(i) => {
                t3(&mut i.insert);
                i.u = m.apply_vec(i.u.xy()).to3(0.0);
                i.v = m.apply_vec(i.v.xy()).to3(0.0);
            }
            EntityKind::Wipeout(w) => w.boundary.iter_mut().for_each(|p| *p = m.apply(*p)),
            EntityKind::Table(t) => {
                if let Some(b) = &mut t.breaks {
                    b.height *= s;
                    b.spacing *= s;
                    b.heights.iter_mut().for_each(|h| *h *= s);
                    b.offsets.iter_mut().for_each(|o| *o = m.apply_vec(*o));
                }
                t3(&mut t.insert);
                t.col_widths.iter_mut().for_each(|w| *w *= s);
                t.row_heights.iter_mut().for_each(|h| *h *= s);
                t.text_height *= s;
            }
            EntityKind::Tolerance(t) => {
                t3(&mut t.insert);
                // Like text with MIRRTEXT = 0: a mirrored frame keeps reading left to right.
                t.dir = Vec2::from_angle(readable_rotation(t.rotation(), rot, mirror)).to3(0.0);
            }
            EntityKind::Unknown(u) if u.is_ole_frame() => {
                u.transform_ole_frame(m);
            }
            EntityKind::Unknown(_) => {}
        }
    }

    /// [`EntityKind::transform`], and whether it moved the object: not one it never moves
    /// ([`EntityKind::transforms`]), nor an OLE frame whose graphics can't take the move.
    pub fn try_transform(&mut self, m: &Mat3) -> bool {
        let moves = self.transforms();
        if let EntityKind::Unknown(u) = self {
            return u.is_ole_frame() && u.transform_ole_frame(m) && moves;
        }
        self.transform(m);
        moves
    }

    /// Undo [`EntityKind::transform`] by `m`; false, with nothing changed, when `m` has no inverse.
    ///
    /// The transform by the inverse does, except for text under a mirroring `m`. Where `m` scales
    /// unevenly, text keeps reading forward, so it takes only the stretch of `m`, and the stretch of
    /// the inverse is along other axes than the inverse of that stretch. Where it scales evenly, the
    /// text of a block reference turns by the angle of `m` and again by the angle of the inverse,
    /// and a reflection's two angles don't cancel, so that turn is taken back.
    pub fn transform_back(&mut self, m: &Mat3) -> bool {
        let Some(inv) = m.inverse() else { return false };
        let reflects_evenly = m.is_mirroring() && m.similarity_scale().is_some();
        let shapes: Vec<Option<Text>> = if m.is_mirroring() && m.similarity_scale().is_none() {
            let back = |t: &Text, mirror| {
                let mut t = t.clone();
                text_stretch(m, mirror).inverse().is_some_and(|linear| stretch_text(&mut t, &linear)).then_some(t)
            };
            match self {
                EntityKind::Text(t) => vec![back(t, true)],
                EntityKind::AttDef(a) => vec![back(&a.text, true)],
                EntityKind::Insert(i) => i.attribs.iter().map(|a| back(&a.text, false)).collect(),
                EntityKind::MLeader(ml) => ml.block.iter().flat_map(|b| &b.attribs).map(|a| back(&a.text, false)).collect(),
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        self.transform(&inv);
        let texts: Vec<&mut Text> = match self {
            EntityKind::Text(t) => vec![t],
            EntityKind::AttDef(a) => vec![&mut a.text],
            EntityKind::Insert(i) => i.attribs.iter_mut().map(|a| &mut a.text).collect(),
            EntityKind::MLeader(ml) => ml.block.iter_mut().flat_map(|b| &mut b.attribs).map(|a| &mut a.text).collect(),
            _ => Vec::new(),
        };
        for (t, shape) in texts.into_iter().zip(shapes) {
            if let Some(shape) = shape {
                (t.height, t.width_factor, t.oblique, t.rotation) = (shape.height, shape.width_factor, shape.oblique, shape.rotation);
            }
        }
        if reflects_evenly {
            let turn = -(m.rotation() + inv.rotation());
            let attribs: Vec<&mut Attrib> = match self {
                EntityKind::Insert(i) => i.attribs.iter_mut().collect(),
                EntityKind::MLeader(ml) => ml.block.iter_mut().flat_map(|b| &mut b.attribs).collect(),
                _ => Vec::new(),
            };
            for a in attribs {
                a.text.rotation = cadcraft_geom::norm_angle(a.text.rotation + turn);
            }
        }
        true
    }

    /// Whether [`EntityKind::transform`] moves this object. A proxy or other object kept only as
    /// its file tags (`Unknown`) is left as it is, except an OLE frame with its corners.
    pub fn transforms(&self) -> bool {
        !matches!(self, EntityKind::Unknown(u) if !u.is_ole_frame() || crate::ole_frame(&u.tags).is_none())
    }

    /// Scale every height of the object by `f` about the height `base_z`: the Z of its points,
    /// its elevation. With [`EntityKind::transform`] scaling about the base point's XY this is a
    /// uniform 3D scale about the base point, as AutoCAD 2024's SCALE makes it. Sizes `transform`
    /// already scales (text and helix heights, an insert's Z scale) are left alone; splines,
    /// regions and wipeouts lie in the XY plane.
    pub fn scale_heights(&mut self, base_z: f64, f: f64) {
        self.place_heights(base_z, f, base_z);
    }

    /// [`EntityKind::scale_heights`] with the height `base_z` landing at `at_z`: the heights of a
    /// block's object where a reference to the block draws it.
    pub fn place_heights(&mut self, base_z: f64, f: f64, at_z: f64) {
        let scale = |h: &mut f64| *h = at_z + (*h - base_z) * f;
        let z = |p: &mut Vec3| scale(&mut p.z);
        let text_z = |t: &mut Text| {
            z(&mut t.insert);
            if let Some(a) = &mut t.align_pt {
                z(a);
            }
        };
        let attribs_z = |attribs: &mut Vec<Attrib>| {
            for a in attribs {
                text_z(&mut a.text);
                if let Some(ml) = &mut a.multiline {
                    z(&mut ml.mtext.insert);
                }
            }
        };
        match self {
            EntityKind::Line(l) => {
                z(&mut l.a);
                z(&mut l.b);
            }
            EntityKind::Point(p) => z(&mut p.p),
            EntityKind::Circle(c) => z(&mut c.center),
            EntityKind::Arc(a) => z(&mut a.center),
            EntityKind::Ellipse(e) => z(&mut e.center),
            EntityKind::LwPolyline(p) => scale(&mut p.elevation),
            EntityKind::Polyline3d(p) => p.points.iter_mut().for_each(z),
            EntityKind::Helix(h) => z(&mut h.center),
            EntityKind::Ray(r) | EntityKind::XLine(r) => z(&mut r.base),
            EntityKind::Text(t) => text_z(t),
            EntityKind::AttDef(a) => {
                text_z(&mut a.text);
                if let Some(ml) = &mut a.multiline {
                    z(&mut ml.mtext.insert);
                }
            }
            EntityKind::MText(t) => z(&mut t.insert),
            EntityKind::Insert(i) => {
                z(&mut i.insert);
                attribs_z(&mut i.attribs);
            }
            EntityKind::Dimension(d) => {
                for p in [&mut d.defpt, &mut d.text_mid, &mut d.p13, &mut d.p14, &mut d.p15, &mut d.p16] {
                    z(p);
                }
                if let Some(j) = &mut d.marks.jog_line {
                    z(j);
                }
                if let Some(j) = &mut d.marks.jogged {
                    z(&mut j.center);
                    z(&mut j.jog);
                }
                d.marks.breaks.iter_mut().for_each(|b| z(&mut b.at));
                d.block = None;
            }
            EntityKind::MLine(ml) => ml.vertices.iter_mut().for_each(|v| z(&mut v.p)),
            EntityKind::Leader(l) => l.vertices.iter_mut().for_each(z),
            EntityKind::MLeader(ml) => {
                ml.leaders.iter_mut().flatten().for_each(z);
                z(&mut ml.landing);
                if let Some(t) = &mut ml.text {
                    z(&mut t.insert);
                }
                if let Some(b) = &mut ml.block {
                    z(&mut b.insert);
                    attribs_z(&mut b.attribs);
                }
            }
            EntityKind::Hatch(h) => scale(&mut h.elevation),
            EntityKind::Solid(so) | EntityKind::Trace(so) => so.corners.iter_mut().for_each(z),
            EntityKind::Face3d(fc) => fc.corners.iter_mut().for_each(z),
            EntityKind::PolyfaceMesh(m) => m.vertices.iter_mut().for_each(z),
            EntityKind::Viewport(v) => z(&mut v.center),
            EntityKind::Image(i) => z(&mut i.insert),
            EntityKind::Table(t) => z(&mut t.insert),
            EntityKind::Tolerance(t) => z(&mut t.insert),
            EntityKind::Spline(_) | EntityKind::Region(_) | EntityKind::Wipeout(_) | EntityKind::Unknown(_) => {}
        }
    }

    /// Whether this is a picture: an IMAGE or an OLE2FRAME, which show four corner grips and a centre grip.
    pub fn is_picture(&self) -> bool {
        match self {
            EntityKind::Image(_) => true,
            EntityKind::Unknown(u) => u.is_ole_frame() && crate::ole_frame(&u.tags).is_some(),
            _ => false,
        }
    }

    /// Grip points (editable defining points), in display order.
    pub fn grips(&self) -> Vec<Vec2> {
        // A broken table has a grip for each part.
        if let EntityKind::Table(t) = self {
            return t.grip_points();
        }
        match self {
            EntityKind::Line(l) => vec![l.a.xy(), l.a.xy().mid(l.b.xy()), l.b.xy()],
            EntityKind::Point(p) => vec![p.p.xy()],
            EntityKind::Circle(c) => {
                let o = c.center.xy();
                vec![o, o + Vec2::X * c.radius, o + Vec2::Y * c.radius, o - Vec2::X * c.radius, o - Vec2::Y * c.radius]
            }
            EntityKind::Arc(a) => {
                let g = GArc::new(a.center.xy(), a.radius, a.start, a.end);
                vec![g.start_point(), g.mid_point(), g.end_point(), a.center.xy()]
            }
            EntityKind::Ellipse(e) => {
                let c = e.center.xy();
                let mj = e.major.xy();
                let mn = mj.perp() * e.ratio;
                vec![c, c + mj, c + mn, c - mj, c - mn]
            }
            EntityKind::LwPolyline(p) => {
                let mut g: Vec<Vec2> = Vec::new();
                let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
                // Compute the segments once, not once per vertex: rebuilding the whole segment
                // vector inside the loop is quadratic in the vertex count (CWE-407).
                let segs = pl.segments();
                for (i, v) in p.vertices.iter().enumerate() {
                    g.push(v.p);
                    if let Some(s) = segs.get(i) {
                        g.push(s.mid());
                    }
                }
                g
            }
            EntityKind::Polyline3d(p) => p.points.iter().map(|q| q.xy()).collect(),
            EntityKind::Spline(s) => {
                if s.fit.is_empty() {
                    // One grip per control vertex: a closed spline's repeats have none (#3566).
                    s.control.iter().take(s.distinct_controls()).copied().collect()
                } else {
                    s.fit.clone()
                }
            }
            EntityKind::Helix(h) => vec![h.center.xy(), h.start_point().xy(), h.end_point().xy()],
            EntityKind::Ray(r) | EntityKind::XLine(r) => vec![r.base.xy(), r.base.xy() + r.dir.xy()],
            EntityKind::Text(t) => vec![t.justify_point()],
            EntityKind::MText(t) => vec![t.insert.xy()],
            EntityKind::AttDef(a) => vec![a.text.justify_point()],
            EntityKind::Insert(i) => std::iter::once(i.insert.xy()).chain(i.grip_attribs().map(|(_, a)| a.text.justify_point())).collect(),
            EntityKind::Dimension(d) => vec![d.p13.xy(), d.p14.xy(), d.defpt.xy(), d.text_mid.xy()],
            EntityKind::MLine(m) => m.points(),
            EntityKind::Leader(l) => l.vertices.iter().map(|v| v.xy()).collect(),
            EntityKind::MLeader(m) => m.leaders.iter().flat_map(|l| l.iter().map(|v| v.xy())).chain(std::iter::once(m.landing.xy())).collect(),
            EntityKind::Hatch(h) => {
                let b = Bounds2::from_points(h.loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)));
                vec![b.center()]
            }
            EntityKind::Solid(s) | EntityKind::Trace(s) => s.corners.iter().map(|c| c.xy()).collect(),
            EntityKind::Face3d(f) => f.corners.iter().map(|c| c.xy()).collect(),
            EntityKind::PolyfaceMesh(m) => m.vertices.iter().map(|v| v.xy()).collect(),
            EntityKind::Region(r) => vec![r.bounds().center()],
            EntityKind::Viewport(v) => {
                let c = v.center.xy();
                let h = Vec2::new(v.width / 2.0, v.height / 2.0);
                Bounds2::new(c - h, c + h).corners().to_vec()
            }
            EntityKind::Image(i) => picture_grips(i.corners()),
            EntityKind::Wipeout(w) => w.vertices().to_vec(),
            EntityKind::Table(t) => vec![t.insert.xy()],
            EntityKind::Tolerance(t) => vec![t.insert.xy()],
            // An OLE object has its frame's corners, in this order whichever two the file gives; its
            // content has none.
            EntityKind::Unknown(u) if u.is_ole_frame() => {
                crate::ole_frame(&u.tags).map_or_else(Vec::new, |f| picture_grips(Bounds2::from_points(f).corners()))
            }
            EntityKind::Unknown(_) => Vec::new(),
        }
    }
}

fn transform_insert(i: &mut Insert, m: &Mat3, s: f64, rot: f64, mirror: bool) {
    let at = m.apply(i.insert.xy());
    (i.insert.x, i.insert.y) = (at.x, at.y);
    for a in &mut i.attribs {
        transform_text(&mut a.text, m, s, rot, false);
        a.transform_multiline(m);
    }
    i.scale.z *= s;
    if let Some((stretch, turned)) = i.stretched(m) {
        i.scale.x *= stretch.x;
        i.scale.y *= stretch.y;
        i.col_spacing *= stretch.x;
        i.row_spacing *= stretch.y;
        i.rotation = turned;
        return;
    }
    i.scale.x *= s;
    i.scale.y *= s;
    i.rotation = cadcraft_geom::norm_angle(i.rotation + rot);
    // Mirrored as AutoCAD 2024 mirrors a block reference: the X scale factor
    // negated, the rotation 180 degrees plus twice the mirror line's angle less the
    // old one, and a MINSERT grid's columns running the other way.
    if mirror {
        i.scale.x = -i.scale.x;
        i.rotation = cadcraft_geom::norm_angle(std::f64::consts::PI + rot - (i.rotation - rot));
        i.col_spacing = -i.col_spacing;
    }
    i.col_spacing *= s;
    i.row_spacing *= s;
}

fn transform_text(t: &mut Text, m: &Mat3, s: f64, rot: f64, mirror: bool) {
    let q = m.apply(t.insert.xy());
    t.insert.x = q.x;
    t.insert.y = q.y;
    if let Some(a) = &mut t.align_pt {
        let q = m.apply(a.xy());
        a.x = q.x;
        a.y = q.y;
    }
    if m.similarity_scale().is_none() && stretch_text(t, &text_stretch(m, mirror)) {
        return;
    }
    // A missing height still comes from the style after scaling.
    if t.height > 1e-9 {
        t.height *= s;
    }
    t.rotation = readable_rotation(t.rotation, rot, mirror);
}

/// What `m` does to the shape of text. The mirroring part of it is left out, as [`transform_text`]
/// does for even scales: all of it with `mirror`, else the part that leaves the drawing's X axis
/// where it lands.
fn text_stretch(m: &Mat3, mirror: bool) -> Mat3 {
    if !m.is_mirroring() {
        *m
    } else if mirror {
        // The symmetric factor of the polar decomposition: the stretch without the reflection.
        let det = m.det().abs();
        let (xx, xy, yy) = (m.a * m.a + m.b * m.b, m.a * m.c + m.b * m.d, m.c * m.c + m.d * m.d);
        let k = (xx + yy + 2.0 * det).sqrt();
        Mat3 { a: (xx + det) / k, b: xy / k, c: xy / k, d: (yy + det) / k, e: 0.0, f: 0.0 }
    } else {
        Mat3 { c: -m.c, d: -m.d, ..*m }
    }
}

/// Stretch the shape of text by `linear`, which scales its axes unevenly and doesn't mirror: the
/// height is scaled across the baseline, the width factor along it, and the slant is what the text
/// takes when it is stretched at an angle, so it is drawn as a block reference stretching it draws
/// it. False, with the text unchanged, when the stretch flattens it.
fn stretch_text(t: &mut Text, linear: &Mat3) -> bool {
    let along = linear.apply_vec(Vec2::from_angle(t.rotation));
    let up = linear.apply_vec(Vec2::from_angle(t.rotation + std::f64::consts::FRAC_PI_2));
    let width = along.len();
    let height = linear.det() / width;
    // Backwards or upside-down text alone leans the other way in the drawing.
    let lean = if t.backwards == t.upside_down { 1.0 } else { -1.0 };
    let slant = (lean * up.dot(along) / width + width * t.oblique.tan()) / height;
    // A text its file stored without a height (the DXF reader keeps 1e-9) takes its style's when it
    // is drawn: a multiple of that 1e-9 would be drawn, too small to see. Its width is still right.
    let taller = if t.height > 1e-9 { height } else { 1.0 };
    let width_factor = t.width_factor * width / taller;
    if !(height > 0.0 && width_factor.is_finite() && slant.is_finite()) {
        return false;
    }
    t.height *= taller;
    t.width_factor = width_factor;
    t.oblique = slant.atan();
    t.rotation = cadcraft_geom::norm_angle(along.angle());
    true
}

/// The rotation of text after a transform that turns by `rot`. A mirroring transform leaves it as
/// it is, so mirrored text keeps reading left to right (MIRRTEXT 0): adding `rot` would turn it
/// upside down about a vertical mirror line. TEXT and TOLERANCE follow this rule.
fn readable_rotation(rotation: f64, rot: f64, mirror: bool) -> f64 {
    cadcraft_geom::norm_angle(if mirror { rotation } else { rotation + rot })
}

/// The rotation of text that a mirroring transform reflects along with the rest.
fn reflected_rotation(rotation: f64, rot: f64, mirror: bool) -> f64 {
    cadcraft_geom::norm_angle(if mirror { rot - rotation } else { rotation + rot })
}

#[cfg(test)]
mod grip_tests {
    use super::*;
    use cadcraft_geom::PolyVertex;

    #[test]
    fn handle_parse_hex_accepts_only_hex_digits() {
        assert_eq!(Handle::parse_hex("1a"), Some(Handle(0x1A)));
        assert_eq!(Handle::parse_hex(" 1A "), Some(Handle(0x1A)));
        for bad in ["+1A", "-1A", "", "+", "1 A"] {
            assert_eq!(Handle::parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn polyline_grips_are_vertices_and_midpoints() {
        // Grips are each vertex plus the midpoint of each segment; the segment vector is computed
        // once rather than rebuilt per vertex (CWE-407, row 35).
        let verts: Vec<PolyVertex> = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)].iter().map(|&(x, y)| PolyVertex::new(Vec2::new(x, y))).collect();
        let e = EntityKind::LwPolyline(LwPolyline { vertices: verts, closed: false, const_width: 0.0, elevation: 0.0, plinegen: false });
        let g = e.grips();
        // 3 vertices + 2 segment midpoints.
        assert_eq!(g.len(), 5, "{g:?}");
        assert!(g.contains(&Vec2::new(0.0, 0.0)) && g.contains(&Vec2::new(5.0, 0.0)));
    }
}
