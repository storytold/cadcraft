//! Putting an object where a viewport shows it: its position, its sizes, and what it takes from
//! the space it was drawn in.

use cadcraft_color::Color;
use cadcraft_doc::{Common, DimKind, DimStyle, Drawing, Entity, EntityKind, Handle, Insert, Lineweight, Point, Transparency, Unknown, Viewport};
use cadcraft_geom::{Mat3, Vec2, Vec3};
use cadcraft_render::{dim_block_entities, dimension_in_space};
use serde_json::{Map, Value, json};

use super::{Made, View};
use crate::Result;

/// From a space to the sheet.
#[derive(Clone, Copy)]
pub(super) struct Placing {
    m: Mat3,
    scale: f64,
    /// Factors for the linetype scale of an object, and of a block reference (which multiplies
    /// that of the objects inside, themselves drawn at the reference's scale).
    dashes: f64,
    dashes_inside: f64,
    /// Objects of the sheet itself.
    sheet: bool,
}

/// Properties for a block reference around an object with properties `own`, that keep the look its
/// ByBlock properties have outside a block. It is on the object's layer: layer 0 can be frozen, and
/// what is on layer 0 in it is only seen on layer 0 then.
pub(super) fn around(own: &Common) -> Common {
    Common {
        layer: own.layer.clone(),
        color: Color::Index(7),
        linetype: "Continuous".into(),
        lineweight: Lineweight::Default,
        transparency: Transparency::Percent(0),
        ..Common::default()
    }
}

/// Set the dimension style field `name` in an object's overrides, under whichever of its names
/// (`DIMSCALE`, `scale`) it is there.
fn set(overrides: &mut Map<String, Value>, name: &str, v: f64) {
    overrides.retain(|k, _| DimStyle::field_name(k) != Some(name));
    overrides.insert(name.to_string(), json!(v));
}

/// The size points are drawn at, when it is a fixed one.
pub(super) fn point_size(d: &Drawing) -> Option<f64> {
    let size = d.header.f64("PDSIZE", 0.0);
    (size > 0.0 && cadcraft_render::point_mode_sized(d.header.i64("PDMODE", 0))).then_some(size)
}

impl Placing {
    pub(super) fn sheet() -> Placing {
        Placing { m: Mat3::IDENTITY, scale: 1.0, dashes: 1.0, dashes_inside: 1.0, sheet: true }
    }

    /// Through `vp`; `paper_dashes` (PSLTSCALE): dashes measure the same at any viewport scale.
    pub(super) fn through(vp: &Viewport, paper_dashes: bool) -> Placing {
        let scale = vp.height / vp.view_height;
        let (dashes, dashes_inside) = if paper_dashes { (1.0, 1.0 / scale) } else { (scale, 1.0) };
        Placing { m: vp.model_to_paper_matrix(), scale, dashes, dashes_inside, sheet: false }
    }

    pub(super) fn scale(&self) -> f64 {
        self.scale
    }

    /// The angle the view is turned by on the sheet. Mirrored, the model's X axis points the other
    /// way, which is not a turn.
    fn rotation(&self) -> f64 {
        let r = self.m.rotation();
        if self.m.is_mirroring() { cadcraft_geom::norm_angle(r + std::f64::consts::PI) } else { r }
    }

    /// Whether the view is turned on the sheet.
    fn turned(&self) -> bool {
        self.m.rotation().abs() > 1e-9
    }

    pub(super) fn matrix(&self) -> &Mat3 {
        &self.m
    }

    /// `e` (at its size for this view, and shown in it) as `view` shows it, on the sheet. `None`
    /// for another application's object that has no picture.
    pub(super) fn put(&self, d: &Drawing, view: &mut View, made: &mut Made, e: Entity) -> Result<Option<Entity>> {
        self.put_at(d, view, made, e, 0)
    }

    fn put_at(&self, d: &Drawing, view: &mut View, made: &mut Made, mut e: Entity, depth: usize) -> Result<Option<Entity>> {
        e.common.anno_scales.clear();
        e.common.anno_moves.clear();
        // A dimension's own block, and the picture of another application's object, are made below.
        if !matches!(e.kind, EntityKind::Unknown(_)) && (self.sheet || !matches!(e.kind, EntityKind::Dimension(_))) {
            view.parts(d, made, &mut e, depth)?;
        }
        if let Some(l) = view.layer(&e.common.layer) {
            e.common.layer.clone_from(l);
        }
        if let EntityKind::Unknown(u) = &e.kind
            && !u.is_ole_frame()
        {
            return self.picture(d, view, made, (&e.common, u), depth);
        }
        if self.sheet {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                // A factor for paper space only (negative) would not count in model space.
                let st = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
                if st.linear_factor < 0.0 {
                    set(&mut dm.overrides, "linearFactor", st.linear_factor_in(true));
                }
            }
            return Ok(Some(e));
        }
        // Text that matches the layout's orientation is level on the sheet.
        if e.common.matches_layout_orientation() {
            let level = if self.m.is_mirroring() { self.rotation() } else { -self.rotation() };
            match &mut e.kind {
                EntityKind::Text(t) => t.rotation = level,
                EntityKind::MText(t) => t.rotation = level,
                _ => {}
            }
        }
        if depth == 0
            && let Some(at) = self.whole(d, &e)
        {
            // Its picture goes along as this view shows it.
            if matches!(e.kind, EntityKind::Dimension(_)) {
                view.parts(d, made, &mut e, depth)?;
            }
            return self.scaled(made, e, at).map(Some);
        }
        // Text takes the height it is drawn at (a style's fixed height) before it is scaled.
        if matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::Insert(_) | EntityKind::MLeader(_)) {
            e = d.anno_scaled(&e, 1.0);
        }
        e.common.thickness *= self.scale;
        e.common.ltscale *= if matches!(e.kind, EntityKind::Insert(_)) { self.dashes_inside } else { self.dashes };
        let mut drawn = None;
        match &mut e.kind {
            EntityKind::Dimension(dm) => {
                // Its picture. Turned, one is made where the file had none: drawn anew from its
                // points, text that keeps itself readable would turn over.
                let picture = match dm.block.take().and_then(|n| d.block(&n)).filter(|b| !b.entities.is_empty()) {
                    // As the file has it: at the insertion point's offset (DXF group 12).
                    Some(b) => Some((b.entities.iter().map(|e| (**e).clone()).collect(), dm.insertion_point.xy())),
                    None if self.turned() => Some((dim_block_entities(d, dm, "0", false), Vec2::ZERO)),
                    None => None,
                };
                let st = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
                // Text level in the model is level with the view.
                if self.turned() {
                    let angle = dimension_in_space(d, dm, false).text_angle;
                    if dm.text_rotation != 0.0 || (angle == 0.0 && (st.text_inside_horizontal || st.text_outside_horizontal)) {
                        dm.text_rotation = angle + self.m.rotation();
                    }
                }
                set(&mut dm.overrides, "scale", st.effective_scale(d.header.f64("DIMSCALE", 1.0)) * self.scale);
                if !matches!(dm.kind, DimKind::Angular | DimKind::Angular3P) {
                    // The distances are the sheet's now; the text still tells the model's.
                    set(&mut dm.overrides, "linearFactor", st.linear_factor_in(false) / self.scale);
                }
                dm.assoc.clear();
                dm.insertion_point = Vec3::ZERO;
                e.kind.transform(&self.m);
                if depth == 0
                    && let Some((picture, offset)) = picture
                {
                    let own = Placing { m: self.m.then_before(Mat3::translate(offset)), ..*self };
                    let mut parts = Vec::new();
                    for part in picture {
                        if part.common.layer == "0" || !view.is_frozen(&part.common.layer) {
                            parts.extend(own.put_at(d, view, made, part, 1)?);
                        }
                    }
                    made.room(parts.len())?;
                    drawn = Some(made.block("*D", Vec3::ZERO, parts));
                }
            }
            EntityKind::Leader(l) => {
                let st = d.dim_style(&l.style).cloned().unwrap_or_default().with_overrides(&l.overrides);
                set(&mut l.overrides, "scale", st.effective_scale(d.header.f64("DIMSCALE", 1.0)) * self.scale);
                e.kind.transform(&self.m);
            }
            EntityKind::Hatch(h) => {
                h.associative = false;
                e.kind.transform(&self.m);
            }
            k => k.transform(&self.m),
        }
        e.kind.scale_heights(0.0, self.scale);
        // Last: changes to a dimension's points drop its picture.
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = drawn;
        }
        Ok(Some(e))
    }

    /// The point an object is scaled about when it goes on the sheet inside a block drawn at the
    /// viewport's scale, because it has no size of its own to change: a feature control frame
    /// (its size is its style's), a point drawn at a fixed size, an OLE object that can't turn,
    /// and in a turned view a table (it has no angle), an ordinate dimension (it measures along the
    /// axes) and a multileader with a short line to its text or block (it is drawn level). In a
    /// view from below, which shows the model mirrored, so does all that would stay readable or
    /// keep the direction of its pattern.
    fn whole(&self, d: &Drawing, e: &Entity) -> Option<Vec3> {
        if self.m.is_mirroring() {
            match &e.kind {
                EntityKind::Insert(i) if !i.attribs.is_empty() => return Some(i.insert),
                EntityKind::Text(_)
                | EntityKind::MText(_)
                | EntityKind::AttDef(_)
                | EntityKind::Dimension(_)
                | EntityKind::MLeader(_)
                | EntityKind::Table(_)
                | EntityKind::Hatch(_) => {
                    let b = cadcraft_doc::entity_bounds(d, e, 0);
                    return Some(if b.is_empty() { Vec3::ZERO } else { b.min.to3(0.0) });
                }
                _ => {}
            }
        }
        match &e.kind {
            EntityKind::Tolerance(t) => Some(t.insert),
            EntityKind::Table(t) => self.turned().then_some(t.insert),
            EntityKind::Dimension(dm) => (matches!(dm.kind, DimKind::Ordinate { .. }) && self.turned()).then_some(dm.p13),
            EntityKind::MLeader(m) => (m.dogleg != 0.0 && self.turned()).then_some(m.landing),
            EntityKind::Point(p) => point_size(d).map(|_| p.p),
            EntityKind::Unknown(u) if u.is_ole_frame() && !cadcraft_doc::ole_frame_accepts(&self.m) => {
                let b = cadcraft_geom::Bounds2::from_points(cadcraft_doc::ole_frame(&u.tags)?);
                Some(b.min.to3(0.0))
            }
            _ => None,
        }
    }

    /// The reference that shows block `block`, whose base point is `base` in the space viewed.
    fn reference(&self, block: String, base: Vec3) -> EntityKind {
        let at = self.m.apply(base.xy()).to3(base.z * self.scale);
        let x = if self.m.is_mirroring() { -self.scale } else { self.scale };
        EntityKind::Insert(Insert { block, insert: at, scale: Vec3::new(x, self.scale, self.scale), rotation: self.rotation(), ..Default::default() })
    }

    /// `e` in a block drawn at the viewport's scale. Points share one block: a drawing can have
    /// many thousands of them.
    fn scaled(&self, made: &mut Made, e: Entity, base: Vec3) -> Result<Entity> {
        if let EntityKind::Point(p) = &e.kind {
            let block = match made.points.get(&p.angle.to_bits()) {
                Some(b) => b.clone(),
                None => {
                    let common = Common {
                        color: Color::ByBlock,
                        linetype: "ByBlock".into(),
                        lineweight: Lineweight::ByBlock,
                        transparency: Transparency::ByBlock,
                        ..Common::default()
                    };
                    let point = Entity { handle: Handle(0), common, kind: EntityKind::Point(Point { p: Vec3::ZERO, angle: p.angle }) };
                    made.room(1)?;
                    let b = made.block("*U", Vec3::ZERO, vec![point]);
                    made.points.insert(p.angle.to_bits(), b.clone());
                    b
                }
            };
            return Ok(Entity { handle: e.handle, kind: self.reference(block, p.p), common: e.common });
        }
        made.room(1)?;
        let common = Common { ltscale: self.dashes_inside, ..around(&e.common) };
        let handle = e.handle;
        let block = made.block("*U", base, vec![e]);
        Ok(Entity { handle, common, kind: self.reference(block, base) })
    }

    /// Another application's object as a block of the picture it brought with it. Layer 0 and
    /// ByBlock in the picture stand for the object's own, as in a block.
    fn picture(&self, d: &Drawing, view: &mut View, made: &mut Made, (common, u): (&Common, &Unknown), depth: usize) -> Result<Option<Entity>> {
        let parts = view.picture(d, made, u, depth)?;
        if parts.is_empty() {
            return Ok(None);
        }
        let mut common = common.clone();
        common.ltscale *= self.dashes_inside;
        let block = made.block("*U", Vec3::ZERO, parts);
        Ok(Some(Entity { handle: Handle(0), common, kind: self.reference(block, Vec3::ZERO) }))
    }
}
