use super::{Accept, DimAssoc, DimKind, Dimension, EntityKind, Handle, Input, Prompt, Result, Segment, Session, Value, Vec2, Vec3, v3};

pub(super) fn style(s: &Session) -> String {
    s.doc().map(|d| d.header.str("DIMSTYLE", "Standard")).unwrap_or_else(|_| "Standard".into())
}

pub(super) fn dim(s: &Session, kind: DimKind, defpt: Vec2, p13: Vec2, p14: Vec2, p15: Vec2, text: &str) -> EntityKind {
    EntityKind::Dimension(Dimension {
        kind,
        defpt: v3(defpt),
        text_mid: Vec3::ZERO,
        p13: v3(p13),
        p14: v3(p14),
        p15: v3(p15),
        p16: v3(Vec2::ZERO),
        text: text.into(),
        style: style(s),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: s.doc().map(|d| d.dim_overrides()).unwrap_or_default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    })
}

/// Horizontal (0) or vertical (90°) from where the dimension line is placed (AutoCAD's rule).
fn auto_rotation(p1: Vec2, p2: Vec2, at: Vec2) -> f64 {
    let (x0, x1) = (p1.x.min(p2.x), p1.x.max(p2.x));
    let (y0, y1) = (p1.y.min(p2.y), p1.y.max(p2.y));
    let outside_y = at.y < y0 || at.y > y1;
    let outside_x = at.x < x0 || at.x > x1;
    if outside_x && !outside_y { std::f64::consts::FRAC_PI_2 } else { 0.0 }
}

/// A linear or aligned dimension's kind; without a rotation, horizontal or vertical along axes turned
/// `ucs` radians (the current UCS's at the command line; the world's for JSON).
pub(super) fn linear_kind(p1: Vec2, p2: Vec2, at: Vec2, rotation: Option<f64>, aligned: bool, ucs: f64) -> DimKind {
    if aligned {
        return DimKind::Aligned;
    }
    let ucs = if ucs.is_finite() { ucs } else { 0.0 };
    let auto = || auto_rotation(p1.rotate(-ucs), p2.rotate(-ucs), at.rotate(-ucs)) + ucs;
    DimKind::Linear { rotation: rotation.unwrap_or_else(auto) }
}

/// Add a dimension. With DIMASSOC 2, definition points that sit on object endpoints,
/// vertices or centres are attached to them (associative dimensions).
pub(super) fn add_dim(s: &mut Session, k: EntityKind) -> Result<Handle> {
    add_dim_with_auto_assoc(s, k, true)
}

/// Add a linear or aligned dimension of the selected object `h`, attached to that object only,
/// never to another one that shares a definition point (#1775).
pub(super) fn add_dim_on(s: &mut Session, mut k: EntityKind, h: Handle) -> Result<Handle> {
    if let EntityKind::Dimension(dm) = &mut k
        && assoc_enabled(s)
    {
        dm.assoc = crate::assoc::assoc_on(s.doc()?, h, &[("p13", dm.p13.xy()), ("p14", dm.p14.xy())]);
    }
    add_dim_with_auto_assoc(s, k, false)
}

fn add_dim_with_auto_assoc(s: &mut Session, k: EntityKind, auto_assoc: bool) -> Result<Handle> {
    let mut k = k;
    if auto_assoc
        && let EntityKind::Dimension(dm) = &mut k
        && dm.assoc.is_empty()
        && assoc_enabled(s)
    {
        dm.assoc = crate::assoc::reassociate(s.doc()?, &s.space(), dm);
    }
    add_measured(s, k)
}

/// Add a dimension whose associations are already set, with its own measurement and automatic text
/// position, and make it the one DIMCONTINUE and DIMBASELINE go on from.
pub(super) fn add_measured(s: &mut Session, mut k: EntityKind) -> Result<Handle> {
    // The measurement is what the DXF/DWG writer computes from the geometry (group 42); filling it
    // in now means queries show it before the drawing is saved and reopened (#2421).
    // So is the text position the writer puts in group 11 when the user has not placed the text.
    if let EntityKind::Dimension(dm) = &mut k
        && let Ok(d) = s.doc()
    {
        crate::assoc::remeasure(dm, d, s.space().is_paper());
        // DIMLFAC can carry a finite length out of range. Refuse before the dimension is added,
        // so the drawing and the dimension DIMCONTINUE and DIMBASELINE go on from stay as they were.
        if !dm.measurement.is_finite() {
            return Err(super::bad(
                "dimension",
                "the result is too large: the dimension would get an infinite or undefined measurement. Nothing was changed",
            ));
        }
    }
    let h = s.add_dimension(k)?;
    s.last_dim = Some(h);
    Ok(h)
}

/// Only DIMASSOC mode 2 attaches newly created dimensions to their source geometry.
pub(super) fn assoc_enabled(s: &Session) -> bool {
    // Mode 1 keeps a dimension as one object without linking it to source geometry.
    s.doc().map(|d| d.header.i64("DIMASSOC", 2) == 2).unwrap_or(false)
}

pub(super) fn with_assoc(k: EntityKind, assoc: Vec<DimAssoc>) -> EntityKind {
    match k {
        EntityKind::Dimension(mut d) => {
            d.assoc = assoc;
            EntityKind::Dimension(d)
        }
        other => other,
    }
}

/// Centre and radius of a circle/arc entity.
pub(super) fn circle_of(s: &Session, h: Handle) -> Option<(Vec2, f64)> {
    match &s.doc().ok()?.entity(h)?.kind {
        EntityKind::Circle(c) => Some((c.center.xy(), c.radius)),
        EntityKind::Arc(a) => Some((a.center.xy(), a.radius)),
        _ => None,
    }
}

/// A circle with no size (for example, a zero radius read from a file) makes a degenerate dimension.
fn usable_radial_geometry((c, r): &(Vec2, f64)) -> bool {
    c.is_finite() && r.is_finite() && *r > 0.0
}

/// Radial geometry and the object it was taken from: a circle or arc, or a polyline with the
/// index of its arc segment. A circle or arc inside a block reference has no source to attach to.
#[derive(Clone, Copy)]
pub(super) struct RadialTarget {
    pub(super) geometry: (Vec2, f64),
    source: Option<(Handle, Option<usize>)>,
}

impl RadialTarget {
    /// Add the dimension attached to its source, never to another curve that has the same centre
    /// and radius (#3744).
    pub(super) fn add_dim(self, s: &mut Session, mut k: EntityKind) -> Result<Handle> {
        if let EntityKind::Dimension(dm) = &mut k
            && let Some((h, segment)) = self.source
            && assoc_enabled(s)
        {
            dm.assoc = crate::assoc::radial_assoc(s.doc()?, h, segment, dm.kind == DimKind::Diameter, dm.defpt.xy(), dm.p15.xy());
        }
        add_dim_with_auto_assoc(s, k, false)
    }
}

/// Centre and radius of `h` for programmatic radial dimensions: a circle or arc, the polyline arc
/// segment at `pick`, or a polyline's sole arc segment when `pick` is omitted.
pub(super) fn radial_of(s: &Session, h: Handle, pick: Option<Vec2>) -> Option<RadialTarget> {
    if let Some(geometry) = circle_of(s, h) {
        return Some(RadialTarget { geometry, source: Some((h, None)) });
    }
    let EntityKind::LwPolyline(pl) = &s.doc().ok()?.entity(h)?.kind else { return None };
    let mut arcs = crate::assoc::arc_segments(pl);
    let (i, arc) = if let Some(p) = pick {
        let Segment::Arc { arc: picked, .. } = segment_at(s, h, p)? else { return None };
        arcs.find(|(_, arc)| *arc == picked)?
    } else {
        let only = arcs.next()?;
        if arcs.next().is_some() {
            return None;
        }
        only
    };
    Some((arc.center, arc.radius)).filter(usable_radial_geometry).map(|geometry| RadialTarget { geometry, source: Some((h, Some(i))) })
}

/// The dimension line location of a radius/diameter dimension puts the text there, inside or
/// outside the circle, as a user-positioned text (DXF flag 70 bit 128), like AutoCAD.
pub(super) fn text_at(mut k: EntityKind, at: Vec2) -> EntityKind {
    if let EntityKind::Dimension(d) = &mut k {
        d.text_mid = v3(at);
        d.user_text_pos = true;
    }
    k
}

pub(super) fn hex_param(p: &Value, key: &str) -> Option<Handle> {
    p.get(key).and_then(|v| v.as_str().and_then(Handle::parse_hex).or_else(|| v.as_u64().map(Handle)))
}

// ---------------- interactive ----------------

pub(super) fn pick_at(s: &Session, p: Vec2) -> Option<Handle> {
    let ap = s.pixel_size() * s.settings.pickbox.max(1.0) * 1.5;
    s.pick_object(&s.space(), p, ap).ok().flatten()
}

/// Most objects of a block reference looked at for one pick (nested references included).
const MAX_NESTED_PICK: usize = 100_000;

/// The radial geometry picked at `p`, in drawing coordinates: a circle, arc, or polyline arc
/// segment in the drawing, or a circle or arc inside the picked block reference (including nested
/// references, #1967). A pick on a block's line is not a circle; a circle scaled unevenly by a
/// reference is drawn as an ellipse and is not taken either.
pub(super) fn circle_at(s: &Session, p: Vec2) -> Option<RadialTarget> {
    let h = pick_at(s, p)?;
    if let Some(target) = radial_of(s, h, Some(p)) {
        return usable_radial_geometry(&target.geometry).then_some(target);
    }
    let d = s.doc().ok()?;
    let e = d.entity(h)?;
    let (EntityKind::Insert(ins), layer) = (&e.kind, &e.common.layer) else { return None };
    let ap = crate::cmd::curves::pick_aperture(s);
    let mut nearest: Option<(f64, Option<(Vec2, f64)>)> = None;
    let mut budget = crate::snap::Budget::new(MAX_NESTED_PICK);
    // Inside a layout viewport, what its frozen layers hold isn't drawn there.
    let frozen = s.state().ok().and_then(|st| st.active_viewport().map(|(_, vp)| vp.frozen_layers)).unwrap_or_default();
    let inside = crate::snap::Inside::drawn(&frozen);
    crate::snap::block_leaves(d, ins, layer, &cadcraft_geom::Mat3::IDENTITY, None, 0, &mut budget, inside, &mut |entity, m, _, _| {
        let k = &entity.kind;
        // Measured on what is drawn, as any pick measures (text inside its box, a SOLID inside
        // its fill, a ray only ahead of its start), on the object placed by the reference. A curve
        // the reference scales unevenly is drawn as an ellipse, which placing the object doesn't
        // make, so it is measured on its exactly placed primitives instead.
        let dist = match (k, m.similarity_scale()) {
            (EntityKind::Circle(_) | EntityKind::Arc(_) | EntityKind::Ellipse(_), None) => {
                k.prims().iter().map(|pr| crate::cmd::curves::prim_distance(&crate::snap::xform_prim(pr, m), p)).fold(f64::INFINITY, f64::min)
            }
            _ => {
                let mut placed = k.clone();
                placed.transform(m);
                crate::select::entity_distance(d, &cadcraft_doc::Entity::new(Handle(0), placed), p, ap / 4.0)
            }
        };
        if !dist.is_finite() || dist > ap {
            return;
        }
        let circle = m.similarity_scale().and_then(|scale| match k {
            EntityKind::Circle(c) => Some((m.apply(c.center.xy()), c.radius * scale)),
            EntityKind::Arc(a) => Some((m.apply(a.center.xy()), a.radius * scale)),
            _ => None,
        });
        // The nearest wins; at the same distance, a circle or arc over anything else.
        let better = nearest.is_none_or(|(best, held)| dist < best || (dist <= best && held.is_none() && circle.is_some()));
        if better {
            nearest = Some((dist, circle));
        }
    });
    nearest.and_then(|(_, c)| c).filter(usable_radial_geometry).map(|geometry| RadialTarget { geometry, source: None })
}

/// The straight or curved piece of `h` picked at `p`: a line, an arc, or the polyline segment nearest `p`.
pub(in crate::cmd) fn segment_at(s: &Session, h: Handle, p: Vec2) -> Option<Segment> {
    match &s.doc().ok()?.entity(h)?.kind {
        EntityKind::Line(l) => Some(Segment::Line(cadcraft_geom::Line::new(l.a.xy(), l.b.xy()))),
        EntityKind::Arc(a) => Some(Segment::Arc { arc: cadcraft_geom::Arc::new(a.center.xy(), a.radius, a.start, a.end), ccw: true }),
        EntityKind::LwPolyline(pl) => cadcraft_geom::Polyline { vertices: pl.vertices.clone(), closed: pl.closed }
            .segments()
            .into_iter()
            .min_by(|x, y| x.closest(p).dist(p).total_cmp(&y.closest(p).dist(p))),
        _ => None,
    }
}

/// What a dimension placement prompt asks after Mtext, Text or Angle.
#[derive(Clone, Copy, PartialEq)]
enum DimAsk {
    Text,
    Angle,
}

/// The Mtext / Text / Angle options of the dimension placement prompts: replace the measured text
/// (`<>` stands for the measurement) and rotate the text.
#[derive(Default)]
pub(super) struct DimText {
    text: String,
    angle: f64,
    asking: Option<DimAsk>,
}

impl DimText {
    /// Opens the sub-prompt for Mtext, Text or Angle; `false` for any other keyword.
    pub(super) fn keyword(&mut self, k: &str) -> bool {
        self.asking = match k {
            "Mtext" | "Text" => Some(DimAsk::Text),
            "Angle" => Some(DimAsk::Angle),
            _ => return false,
        };
        true
    }
    pub(super) fn prompt(&self) -> Option<Prompt> {
        Some(match self.asking? {
            DimAsk::Text => Prompt::new("Enter dimension text (<> = measurement)", Accept::TEXT),
            DimAsk::Angle => Prompt::new("Specify angle of dimension text", Accept::NUMBER),
        })
    }
    /// Takes the answer to the open sub-prompt (Enter keeps the current value); `false` when none is open.
    pub(super) fn answer(&mut self, s: &mut Session, i: &Input) -> bool {
        let Some(a) = self.asking else { return false };
        match (a, i) {
            (DimAsk::Text, Input::Text(t)) => self.text = t.clone(),
            (DimAsk::Angle, Input::Text(t)) => match s.angle_settings().direction(t) {
                Some(r) => self.angle = r,
                None => {
                    s.echo("Requires a valid angle.");
                    return true;
                }
            },
            _ => {}
        }
        self.asking = None;
        true
    }
    /// `k` with this text and text angle.
    pub(super) fn apply(&self, mut k: EntityKind) -> EntityKind {
        if let EntityKind::Dimension(d) = &mut k {
            d.text = self.text.clone();
            d.text_rotation = self.angle;
        }
        k
    }
}
