use super::{Color, Common, Lineweight, PolyVertex, Rgb, Tag, Transparency, Vec2, Vec3};
use std::borrow::Cow;

/// Value lookup helpers over an entity's tags.
pub(super) struct T<'a>(pub(super) &'a [Tag]);

impl T<'_> {
    pub(super) fn f(&self, code: i32) -> Option<f64> {
        self.0.iter().find(|t| t.code == code).map(Tag::f64)
    }
    pub(super) fn fd(&self, code: i32, d: f64) -> f64 {
        self.f(code).unwrap_or(d)
    }
    pub(super) fn i(&self, code: i32) -> Option<i64> {
        self.0.iter().find(|t| t.code == code).map(Tag::i64)
    }
    pub(super) fn s(&self, code: i32) -> Option<String> {
        self.0.iter().find(|t| t.code == code).map(Tag::str)
    }
    pub(super) fn p(&self, code: i32) -> Vec3 {
        Vec3::new(self.fd(code, 0.0), self.fd(code + 10, 0.0), self.fd(code + 20, 0.0))
    }
    /// A view's centre in the drawing. The DXF stores it in display coordinates (`center`), whose
    /// origin is the view target (`target`), so the point in the middle of a plan view is their
    /// sum: a file whose view centre is 0,0 keeps the location in the target (#2492). A sum that
    /// overflows leaves the stored centre.
    pub(super) fn view_center(&self, center: i32, target: i32, twist: f64) -> Vec2 {
        crate::dxf_ext::dcs_center_to_model(self.p(center).xy(), twist, self.p(target).xy())
    }
    pub(super) fn all_f(&self, code: i32) -> Vec<f64> {
        self.0.iter().filter(|t| t.code == code).map(Tag::f64).collect()
    }
    pub(super) fn pts(&self, code: i32) -> Vec<Vec2> {
        let xs = self.all_f(code);
        let ys = self.all_f(code + 10);
        xs.into_iter().zip(ys).map(|(x, y)| Vec2::new(x, y)).collect()
    }
}

/// An entity's group 440: `0x01` in the top byte is ByBlock, `0x02` a fixed alpha (mapped to a
/// percentage as for layers), anything else ByLayer.
fn transparency_440(v: i64) -> Transparency {
    match (v >> 24) & 0xff {
        1 => Transparency::ByBlock,
        2 => {
            let alpha = u32::try_from(v & 0xff).unwrap_or(255);
            let opaque = (alpha * 100 + 127) / 255;
            Transparency::Percent(u8::try_from(100u32.saturating_sub(opaque).min(90)).unwrap_or(90))
        }
        _ => Transparency::ByLayer,
    }
}

/// The tags outside application-defined groups (`102 {` to `102 }`, whose codes are the
/// application's), with their positions in `tags`.
pub(super) fn outside_app(tags: &[Tag]) -> impl Iterator<Item = (usize, &Tag)> {
    let mut in_app = false;
    tags.iter().enumerate().filter(move |(_, t)| {
        if t.code == 102 {
            in_app = t.str().starts_with('{');
        }
        !in_app && t.code != 102
    })
}

/// The first group `code` of `tags` outside application-defined groups.
pub(super) fn first_outside_app(tags: &[Tag], code: i32) -> Option<&Tag> {
    outside_app(tags).find(|(_, t)| t.code == code).map(|(_, t)| t)
}

/// The AcDbEntity group codes a writer can put after the entity's own subclass marker instead
/// (DXF Reference, Common Group Codes for Entities): paper space, layout, layer, linetype,
/// material, colour, lineweight, linetype scale, visibility, true colour, colour name,
/// transparency, plot style (also 380, ByBlock) and shadow mode.
const ENTITY_CODES: [i32; 15] = [67, 410, 8, 6, 347, 62, 370, 48, 60, 420, 430, 440, 380, 390, 284];

/// Subclasses whose own data uses none of [`ENTITY_CODES`]. In a record made only of these (and
/// AcDbEntity) such a code can only mean the common property, wherever it stands.
const PLAIN_SUBCLASSES: [&str; 14] = [
    "AcDbArc",
    "AcDbBlockReference",
    "AcDbCircle",
    "AcDbEllipse",
    "AcDbFace",
    "AcDbLine",
    "AcDbMInsertBlock",
    "AcDbPoint",
    "AcDbPolyline",
    "AcDbRay",
    "AcDbSpline",
    "AcDbText",
    "AcDbTrace",
    "AcDbXline",
];

/// The groups of the AcDbEntity subclass: the record up to the entity's own subclass marker (all
/// of it in files without markers, and in lists with no AcDbEntity marker, whose layer and colour
/// may follow the entity's marker), or up to an embedded object (101). Later groups reuse the
/// codes: an MTEXT's column width is 48. Markers inside an application-defined group (`102 {`
/// to `102 }`, whose codes are the application's) do not count.
///
/// Some writers put these groups after the entity's own marker (#2856). In a record of
/// [`PLAIN_SUBCLASSES`] they are read wherever they stand, as the DXF Reference asks of a reader
/// ("Do not write programs that rely on the order given here"); a property set inside AcDbEntity
/// wins over a later one. Any other record may reuse the codes, so only one whose AcDbEntity
/// subclass has no layer is read further, and only the run of [`ENTITY_CODES`] right after the
/// marker, without its plot style (380, 390). Only a record with such groups pays for the copy.
///
/// The result may still hold application-defined groups: read it through [`outside_app`].
pub(super) fn entity_groups(tags: &[Tag]) -> Cow<'_, [Tag]> {
    let outside_app = || outside_app(tags);
    let marked = outside_app().any(|(_, t)| t.code == 100 && t.str() == "AcDbEntity");
    let end = outside_app().find(|(_, t)| (marked && t.code == 100 && t.str() != "AcDbEntity") || t.code == 101).map_or(tags.len(), |(i, _)| i);
    let groups = tags.get(..end).unwrap_or(tags);
    let after_own_marker = marked && tags.get(end).is_some_and(|t| t.code == 100);
    if !after_own_marker {
        return Cow::Borrowed(groups);
    }
    let own = || outside_app().skip_while(|(i, _)| *i < end).map(|(_, t)| t).take_while(|t| t.code != 101);
    let plain = own().filter(|t| t.code == 100).all(|marker| PLAIN_SUBCLASSES.iter().any(|name| marker.str() == *name));
    let late: Vec<&Tag> = if plain {
        // A true colour (420) wins over an index (62), and a named plot style (390) over ByBlock
        // (380), whatever their order: a later one must not override what AcDbEntity set.
        let has = |code| self::outside_app(groups).any(|(_, t)| t.code == code);
        let (indexed, by_block) = (has(62), has(380));
        own().filter(|t| ENTITY_CODES.contains(&t.code) && !(indexed && t.code == 420) && !(by_block && matches!(t.code, 380 | 390))).collect()
    } else if self::outside_app(groups).any(|(_, t)| t.code == 8) {
        Vec::new()
    } else {
        let run = tags.get(end + 1..).unwrap_or_default().iter().take_while(|t| t.code != 380 && ENTITY_CODES.contains(&t.code));
        run.filter(|t| t.code != 390).collect()
    };
    if late.is_empty() {
        return Cow::Borrowed(groups);
    }
    Cow::Owned(groups.iter().chain(late).cloned().collect())
}

pub(super) fn common(t: &T) -> Common {
    let groups = entity_groups(t.0);
    let own = |code| first_outside_app(&groups, code);
    let mut c = Common {
        layer: own(8).map_or_else(|| "0".into(), Tag::str),
        linetype: own(6).map_or_else(|| "ByLayer".into(), Tag::str),
        ..Common::default()
    };
    if let Some(v) = own(62).map(Tag::i64) {
        c.color = Color::from_aci(v as i16);
        if v < 0 {
            c.color = Color::ByLayer;
            c.visible = true;
        }
    }
    if let Some(tc) = own(420).map(Tag::i64) {
        c.color = Color::True(Rgb::from_u32(tc as u32));
    }
    if let Some(lw) = own(370).map(Tag::i64) {
        c.lineweight = Lineweight::from_dxf(lw as i16);
    }
    if let Some(s) = own(48).map(Tag::f64) {
        c.ltscale = if s > 0.0 { s } else { 1.0 };
    }
    if own(60).map(Tag::i64) == Some(1) {
        c.visible = false;
    }
    if let Some(v) = own(440).map(Tag::i64) {
        c.transparency = transparency_440(v);
    }
    c.thickness = t.fd(39, 0.0);
    c.extrusion = Vec3::new(t.fd(210, 0.0), t.fd(220, 0.0), t.fd(230, 1.0));
    c
}

/// Apply the OCS → WCS transform for 2D entities with a non-default extrusion.
pub(super) fn ocs(c: &Common, p: Vec3) -> Vec3 {
    ocs_n(c.extrusion, p)
}

pub(super) fn ocs_n(n: Vec3, p: Vec3) -> Vec3 {
    if (n.z - 1.0).abs() < 1e-12 && n.x.abs() < 1e-12 && n.y.abs() < 1e-12 { p } else { cadcraft_geom::Mat4::ocs(n).apply(p) }
}

/// Whether an extrusion direction leaves the Z axis — either way up — by more than noise: that is,
/// whether an entity's OCS points lie in a plane that is not parallel to the XY plane. The 1e-3 of
/// the normal's length is the tolerance the mirrored readers already allow, so an extrusion that
/// only carries noise is not a tilt.
///
/// Unlike [`tilted`], this asks about the plane rather than about how far a point moves: a text at
/// the origin barely moves under a tilt, but the direction it runs in plan does change.
pub(super) fn off_axis(n: Vec3) -> bool {
    n.is_finite() && n.len() > 1e-12 && n.x.hypot(n.y) > 1e-3 * n.len()
}

/// The frame a tilted plane's points are drawn in when the entity cannot hold the plane and is
/// drawn flat, as seen from above: the matrix that takes a point in that plane to the WCS, and the
/// turn a direction at `turn` in the plane (group 50's angle) takes in plan. A direction seen
/// edge-on has no plan direction, so the file's turn is kept for it.
pub(super) fn plan_frame(n: Vec3, turn: f64) -> (cadcraft_geom::Mat4, f64) {
    let m = cadcraft_geom::Mat4::ocs(n);
    let ax = Vec3::new(m.m[0][0], m.m[1][0], m.m[2][0]);
    let ay = Vec3::new(m.m[0][1], m.m[1][1], m.m[2][1]);
    let (sin, cos) = turn.sin_cos();
    let along = Vec2::new(ax.x * cos + ay.x * sin, ax.y * cos + ay.y * sin);
    let angle = if along.len() > 1e-12 { along.y.atan2(along.x) } else { turn };
    (m, angle)
}

/// Whether an object with OCS points `pts` (x, y and elevation) lies in a plane tilted off the
/// XY plane: drawing its points as plan coordinates (x flipped for a mirrored plane, as the
/// readers do) would put some of them off their place seen from above by more than a
/// billionth of the object's size and distance from the origin. A normal that is the Z axis
/// or the Z axis turned over moves nothing, and noise in one moves points by a negligible
/// amount, so those objects keep their arcs; however small the tilt, an object far enough from
/// the origin to be moved visibly is projected. The points are only gathered for a normal off
/// the Z axis: along it (x and y exactly 0, as in nearly every drawing) nothing moves, and
/// sampling every arc of every object for that would be wasted.
pub(super) fn tilted<I: IntoIterator<Item = Vec3>>(n: Vec3, pts: impl FnOnce() -> I) -> bool {
    if !n.is_finite() || n.len() < 1e-12 || (n.x == 0.0 && n.y == 0.0) {
        return false;
    }
    let m = cadcraft_geom::Mat4::ocs(n);
    let flip = if n.z < 0.0 { -1.0 } else { 1.0 };
    let (mut moved, mut reach) = (0.0f64, 1.0f64);
    for p in pts().into_iter().filter(|p| p.is_finite()) {
        let shown = Vec2::new(flip * p.x, p.y);
        moved = moved.max((m.apply(p).xy() - shown).len());
        reach = reach.max(p.x.abs()).max(p.y.abs()).max(p.z.abs());
    }
    moved > 1e-9 * reach
}

/// Points along a run of OCS vertices at `elevation`, for [`tilted`]: its vertices and, on its
/// arcs, points between them (an arc can bulge where its ends don't move).
pub(super) fn run_points(vertices: &[PolyVertex], elevation: f64, closed: bool) -> Vec<Vec3> {
    let mut pts = Vec::with_capacity(vertices.len());
    for (i, v) in vertices.iter().enumerate() {
        pts.push(v.p);
        let next = if i + 1 < vertices.len() {
            vertices.get(i + 1)
        } else if closed {
            vertices.first()
        } else {
            None
        };
        if let Some(w) = next.filter(|_| v.bulge != 0.0) {
            // Each arc sampled from its own size, so a small one next to a long edge counts too.
            let arc = cadcraft_geom::Polyline { vertices: vec![*v, PolyVertex::new(w.p)], closed: false };
            let b = arc.bounds();
            let size = (b.max - b.min).len();
            pts.extend(arc.tessellate(if size.is_finite() && size > 0.0 { size * 0.05 } else { 1e-6 }));
        }
    }
    pts.into_iter().map(|p| p.to3(elevation)).collect()
}

/// The most vertices one tilted run is flattened to: past it, bulged edges are kept as their
/// chords, so a file full of arcs can't ask for gigabytes (one arc adds at most 4,096 more).
const MAX_TILTED_VERTICES: usize = 1_000_000;

/// A run of OCS vertices at `elevation` in the plane of `n` as seen from above in the WCS. A
/// tilted arc is an elliptical arc there, so each bulged edge is flattened (within a thousandth
/// of the edge's own size, up to [`MAX_TILTED_VERTICES`] in all), its width spread evenly along
/// it; vertices that start straight edges keep their widths. Also gives the mean WCS Z, the
/// elevation the flattened run takes.
pub(super) fn plan_of_tilted(n: Vec3, elevation: f64, vertices: &[PolyVertex], closed: bool) -> (Vec<PolyVertex>, f64) {
    let m = cadcraft_geom::Mat4::ocs(n);
    let mut local: Vec<PolyVertex> = Vec::with_capacity(vertices.len());
    for (i, v) in vertices.iter().enumerate() {
        let next = if i + 1 < vertices.len() {
            vertices.get(i + 1)
        } else if closed {
            vertices.first()
        } else {
            None
        };
        match next {
            Some(w) if v.bulge != 0.0 && local.len() < MAX_TILTED_VERTICES => {
                let arc = cadcraft_geom::Polyline { vertices: vec![*v, PolyVertex::new(w.p)], closed: false };
                // From the edge's own size, so a long edge elsewhere can't flatten a small arc away.
                let b = arc.bounds();
                let size = (b.max - b.min).len();
                let edge = arc.tessellate(if size.is_finite() && size > 0.0 { size * 1e-3 } else { 1e-6 });
                // The edge runs from this vertex to the next one in equal turns of its arc; its
                // width changes evenly along it, as a tapered segment's does.
                let steps = edge.len().saturating_sub(1).max(1);
                let width = |k: usize| v.start_width + (v.end_width - v.start_width) * k as f64 / steps as f64;
                local.extend(edge.iter().take(steps).enumerate().map(|(k, p)| PolyVertex {
                    p: *p,
                    bulge: 0.0,
                    start_width: width(k),
                    end_width: width(k + 1),
                }));
            }
            _ => local.push(PolyVertex { bulge: 0.0, ..*v }),
        }
    }
    let to_plan = |p: Vec2| m.apply(Vec3::new(p.x, p.y, elevation));
    let z = if local.is_empty() { elevation } else { local.iter().map(|v| to_plan(v.p).z).sum::<f64>() / local.len() as f64 };
    (local.into_iter().map(|v| PolyVertex { p: to_plan(v.p).xy(), ..v }).collect(), z)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A type whose own data may reuse a common code keeps it: nothing past its marker is taken
    /// while AcDbEntity names the layer.
    #[test]
    fn a_type_that_reuses_common_codes_is_not_read_past_its_marker() {
        let others = [
            "AcDbMText",
            "AcDbHatch",
            "AcDbDimension",
            "AcDbMLeader",
            "AcDbTable",
            "AcDbMPolygon",
            "AcDbProxyEntity",
            "AcDbViewport",
            "AcDbMline",
            "AcDbAttributeDefinition",
        ];
        for marker in others {
            let tags = [
                Tag::s(100, "AcDbEntity"),
                Tag::s(8, "A"),
                Tag::s(100, marker),
                Tag::s(10, "0"),
                Tag::s(62, "3"),
                Tag::s(48, "5"),
                Tag::s(370, "50"),
            ];
            let groups = entity_groups(&tags);
            assert!(matches!(groups, Cow::Borrowed(_)), "{marker}");
            assert_eq!(groups.len(), 2, "{marker}");
        }
        // With no layer in AcDbEntity, the run after the marker is read, without its plot style.
        let tags = [
            Tag::s(100, "AcDbEntity"),
            Tag::s(100, "AcDbHatch"),
            Tag::s(8, "A"),
            Tag::s(390, "1F"),
            Tag::s(62, "3"),
            Tag::s(380, "1"),
            Tag::s(48, "2"),
        ];
        assert_eq!(entity_groups(&tags).iter().map(|t| t.code).collect::<Vec<_>>(), [100, 8, 62]);
    }

    /// A record with nothing after its geometry is read from its own tags, up to its own marker.
    #[test]
    fn a_record_with_nothing_late_is_borrowed_unchanged() {
        let tags =
            [Tag::s(5, "A"), Tag::s(100, "AcDbEntity"), Tag::s(8, "A"), Tag::s(62, "3"), Tag::s(100, "AcDbLine"), Tag::s(10, "0"), Tag::s(11, "1")];
        let groups = entity_groups(&tags);
        assert!(matches!(groups, Cow::Borrowed(_)));
        assert_eq!(groups.len(), 4);
    }

    /// A normal on the Z axis, either way up and of any length, moves no point, so [`tilted`]
    /// answers without sampling the object's arcs; any other normal gathers them.
    #[test]
    fn a_normal_on_the_z_axis_gathers_no_points() {
        let gathered = std::cell::Cell::new(0);
        let pts = || {
            gathered.set(gathered.get() + 1);
            vec![Vec3::new(1.0, 2.0, 3.0)]
        };
        for n in [Vec3::Z, Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 2.5), Vec3::new(-0.0, 0.0, -0.1)] {
            assert!(!tilted(n, pts), "{n:?}");
        }
        assert_eq!(gathered.get(), 0);
        assert!(tilted(Vec3::new(0.0, 0.5, -0.75f64.sqrt()), pts));
        assert!(!tilted(Vec3::new(0.0, 1e-15, 1.0), pts), "noise in a plan normal still moves nothing visible");
        assert_eq!(gathered.get(), 2);
    }
}
