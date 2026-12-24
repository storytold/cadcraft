//! Changing a dynamic block reference's custom properties.
//!
//! A changed reference shows an anonymous block (`*U12`) made from its current one with the
//! change applied, and says so the way AutoCAD's own references do, so AutoCAD still reads it as
//! a reference to the dynamic block: the anonymous block's BLOCK_RECORD carries
//! `AcDbBlockRepBTag` xdata naming the dynamic block's record, each copied object keeps the
//! `AcDbBlockRepETag` xdata that pairs it with its object in the dynamic block, and the reference's
//! `AcDbBlockRepresentation` data holds its values (created when it had none) and its history
//! says what was done to it (AutoCAD replays the history when the dynamic block is redefined).
//!
//! What can change: a visibility state, a lookup value, a distance (linear, polar or XY), an angle,
//! a position and a flip state, with the stretch, move, rotate, flip, scale and array actions they
//! drive and the lookups that follow.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadcraft_geom::{Mat3, Vec2, Vec3};

use super::{ActionKind, DynamicBlock, ParameterKind, Value, dynamic_block, reference};
use crate::foreign::{ForeignExtra, ForeignObject};
use crate::{Block, Drawing, Entity, EntityKind, HAlign, Handle, HatchOpenLoop, RawTag, Text, VAlign};

/// Xdata application naming a copied object's object in the dynamic block (its element tag).
const ETAG: &str = "AcDbBlockRepETag";
/// Xdata application naming an anonymous block's dynamic block.
const BTAG: &str = "AcDbBlockRepBTag";

fn tag(code: i32, value: impl Into<String>) -> RawTag {
    RawTag { code, value: value.into() }
}

/// The element tag (`AcDbBlockRepETag` 1071) in `x`, if it has one.
fn etag_in(x: &[RawTag]) -> Option<i64> {
    let at = x.iter().position(|t| t.code == 1001 && t.value.eq_ignore_ascii_case(ETAG))?;
    x.iter().skip(at + 1).take_while(|t| t.code != 1001).find(|t| t.code == 1071).and_then(|t| t.value.trim().parse().ok())
}

/// The element tag of object `e`: its own xdata (where the importer keeps it), else any kept in the
/// foreign data.
fn etag(d: &Drawing, e: &Entity) -> Option<i64> {
    etag_in(&e.common.xdata).or_else(|| etag_in(&d.foreign.entities.get(&e.handle)?.xdata))
}

/// Each object of `b` keyed by its element tag, or by its position when it has none.
fn by_tag(d: &Drawing, b: &Block) -> Vec<(i64, Handle)> {
    b.entities.iter().enumerate().map(|(i, e)| (etag(d, e).unwrap_or(i as i64 + 1_000_000), e.handle)).collect()
}

/// The file handle of block `name`'s BLOCK_RECORD, as the kept data refers to it.
fn record_handle(d: &Drawing, name: &str) -> Option<Handle> {
    let key = name.to_ascii_uppercase();
    d.foreign.targets.iter().find(|(_, (k, n))| k == "BLOCK_RECORD" && *n == key).map(|(h, _)| *h)
}

/// The object entry `key` of dictionary `dict` refers to.
fn entry(d: &Drawing, dict: Handle, key: &str) -> Option<Handle> {
    dictionary_entry(d.foreign.objects.iter().find(|o| o.handle == dict)?, key)
}

/// The object entry `key` (any case) of dictionary object `o` names.
fn dictionary_entry(o: &ForeignObject, key: &str) -> Option<Handle> {
    let mut tags = o.tags.iter();
    while let Some(t) = tags.next() {
        if t.code == 3 && t.value.eq_ignore_ascii_case(key) {
            return tags.next().filter(|t| t.code == 350 || t.code == 360).and_then(|t| Handle::parse_hex(&t.value));
        }
    }
    None
}

/// Every entry of dictionary `dict`: (key, object).
fn entries(d: &Drawing, dict: Handle) -> Vec<(String, Handle)> {
    d.foreign.objects.iter().find(|o| o.handle == dict).map(dictionary_entries).unwrap_or_default()
}

/// Every entry of dictionary object `o`: (key, object).
fn dictionary_entries(o: &ForeignObject) -> Vec<(String, Handle)> {
    let mut out = Vec::new();
    let mut key: Option<&str> = None;
    for t in &o.tags {
        match t.code {
            3 => key = Some(&t.value),
            350 | 360 => {
                if let (Some(k), Some(h)) = (key.take(), Handle::parse_hex(&t.value)) {
                    out.push((k.to_string(), h));
                }
            }
            _ => {}
        }
    }
    out
}

/// A parameter's value as a change sets it (block coordinates).
#[derive(Clone, Debug, PartialEq)]
enum Val {
    /// A visibility state or lookup value.
    Text(String),
    /// A point parameter's position.
    Point(Vec3),
    /// A two-point parameter's base and end points.
    Points(Vec3, Vec3),
    /// A flip parameter's reflection line (base, end) and whether it is flipped.
    Flip(Vec3, Vec3, bool),
    /// A flip grip's state: its value record's last group 70.
    State(bool),
    /// Where a visibility or lookup parameter is, when an action carries it, with its state or
    /// value (unchanged; its record holds both).
    At(Vec3, String),
}

/// What an action carries of parameter `node`: the value this change has given it so far, else
/// its current one; of a visibility or lookup parameter, its position (its state or value stays).
/// None for a parameter whose state this change sets (it stays where it is).
fn carried(m: &DynamicBlock, values: &BTreeMap<i32, Value>, new: &BTreeMap<i32, Val>, node: i32) -> Option<Val> {
    match new.get(&node) {
        Some(Val::Text(_)) => None,
        Some(v) => Some(v.clone()),
        None => match current(m, values, node)? {
            Val::Text(t) => located(m, values, node).map(|p| Val::At(p, t)),
            v => Some(v),
        },
    }
}

/// Parameter value `v` with each of its points moved by `f` (a visibility or lookup parameter's
/// carried position too); `None` for a value without points (a state or a value alone).
fn moved(v: Val, f: impl Fn(Vec3) -> Vec3) -> Option<Val> {
    Some(match v {
        Val::Point(q) => Val::Point(f(q)),
        Val::At(q, t) => Val::At(f(q), t),
        Val::Points(b, e) => Val::Points(f(b), f(e)),
        Val::Flip(b, e, s) => Val::Flip(f(b), f(e), s),
        Val::Text(_) | Val::State(_) => return None,
    })
}

/// Where a visibility or lookup parameter is on a reference: as its record has it, else as the
/// dynamic block has it.
fn located(m: &DynamicBlock, values: &BTreeMap<i32, Value>, node: i32) -> Option<Vec3> {
    let home = m.parameters.iter().find(|p| p.node == node).and_then(|p| match &p.kind {
        ParameterKind::Visibility { at, .. } | ParameterKind::Lookup { at, .. } => Some(*at),
        _ => None,
    })?;
    Some(match values.get(&node) {
        Some(Value::Text { at: Some(q), .. }) => *q,
        _ => home,
    })
}

/// A rotation parameter's angle (radians, 0 to 2π): its end's direction from its base, from the
/// direction `home` the dynamic block has (base to end).
fn rotation_angle(b: Vec3, e: Vec3, home: (Vec3, Vec3)) -> f64 {
    let (now, zero) = ((e - b).xy(), (home.1 - home.0).xy());
    (now.y.atan2(now.x) - zero.y.atan2(zero.x)).rem_euclid(std::f64::consts::TAU)
}

/// The end point that gives a rotation parameter with base `b` and end `e` the angle `a` from the
/// direction `home` the dynamic block has.
fn rotation_end(b: Vec3, e: Vec3, home: (Vec3, Vec3), a: f64) -> Vec3 {
    let r = (e - b).len();
    let zero = (home.1 - home.0).xy();
    let dir = Vec2::new(zero.y.atan2(zero.x).cos(), zero.y.atan2(zero.x).sin()).rotate(a);
    b + (dir * r).to3(0.0)
}

/// Text `t` carried by `m`, kept readable as AutoCAD keeps it (MIRRTEXT 0). A transform that
/// mirrors keeps the text's mirrored footprint: the text reads in whichever mirrored direction is
/// nearer its own, and a footprint reversed along the text swaps left and right justification
/// (AutoCAD moves the start back by the text's width instead, which draws the same), one reversed
/// across it swaps top and bottom.
fn carry_text(t: &mut Text, m: &Mat3) {
    let u = Vec2::new(t.rotation.cos(), t.rotation.sin());
    let mut k = EntityKind::Text(t.clone());
    k.transform(m);
    let EntityKind::Text(mut after) = k else { return };
    let o = m.apply(Vec2::ZERO);
    let (ex, ey, mu) = (m.apply(Vec2::new(1.0, 0.0)) - o, m.apply(Vec2::new(0.0, 1.0)) - o, m.apply(u) - o);
    if ex.x * ey.y - ex.y * ey.x < 0.0 && mu.len() > 1e-12 {
        // The point the text is placed by, before its justification changes.
        let at = after.justify_point();
        if mu.dot(u) >= 0.0 {
            after.rotation = cadcraft_geom::norm_angle(mu.angle());
            after.valign = match after.valign {
                VAlign::Top => VAlign::Bottom,
                VAlign::Bottom | VAlign::Baseline => VAlign::Top,
                v => v,
            };
        } else {
            after.rotation = cadcraft_geom::norm_angle((mu * -1.0).angle());
            match after.halign {
                HAlign::Left => after.halign = HAlign::Right,
                HAlign::Right => after.halign = HAlign::Left,
                // Placed by both points: they swap ends.
                HAlign::Aligned | HAlign::Fit => {
                    if let Some(a) = after.align_pt {
                        after.align_pt = Some(after.insert);
                        after.insert = a;
                    }
                }
                _ => {}
            }
        }
        if !matches!(after.halign, HAlign::Aligned | HAlign::Fit) {
            let at = at.to3(after.insert.z);
            after.insert = at;
            after.align_pt = (!matches!((after.halign, after.valign), (HAlign::Left, VAlign::Baseline))).then_some(at);
        }
    }
    *t = after;
}

/// A parameter's current value on the reference: the value it was given, else the block's own.
fn current(m: &DynamicBlock, values: &BTreeMap<i32, Value>, node: i32) -> Option<Val> {
    let p = m.parameters.iter().find(|p| p.node == node)?;
    let given = values.get(&node);
    Some(match (&p.kind, given) {
        (_, Some(Value::Text { value, .. })) => Val::Text(value.clone()),
        (_, Some(Value::Point { at })) => Val::Point(*at),
        (_, Some(Value::Points { base, end })) => Val::Points(*base, *end),
        (_, Some(Value::Flip { base, end, flipped })) => Val::Flip(*base, *end, *flipped),
        (ParameterKind::Flip { base, end, .. }, None) => Val::Flip(*base, *end, false),
        (ParameterKind::Visibility { states, .. }, None) => Val::Text(states.first().map(|s| s.name.clone()).unwrap_or_default()),
        (ParameterKind::Point { at, .. }, None) => Val::Point(*at),
        // The block has it at its base point.
        (ParameterKind::BasePoint { .. }, None) => Val::Point(m.base),
        (
            ParameterKind::Linear { base, end, .. }
            | ParameterKind::Polar { base, end, .. }
            | ParameterKind::Xy { base, end, .. }
            | ParameterKind::Rotation { base, end, .. }
            | ParameterKind::Alignment { base, end, .. },
            None,
        ) => Val::Points(*base, *end),
        _ => return None,
    })
}

/// `v` as a value set allows it: the nearest listed value, a multiple of the increment from the
/// minimum, within the minimum and maximum.
fn allowed(set: &super::ValueSet, v: f64) -> f64 {
    let mut v = v;
    if set.is_list() && !set.list.is_empty() {
        v = set.list.iter().copied().fold(f64::NAN, |best, x| if best.is_nan() || (x - v).abs() < (best - v).abs() { x } else { best });
    }
    if set.has_increment() && set.increment > 0.0 {
        let from = if set.has_minimum() { set.minimum } else { 0.0 };
        v = from + ((v - from) / set.increment).round() * set.increment;
    }
    if set.has_minimum() {
        v = v.max(set.minimum);
    }
    if set.has_maximum() && set.maximum > 0.0 {
        v = v.min(set.maximum);
    }
    v
}

/// A linear parameter's points for distance `dist`: the end point moves along the parameter, or
/// both points move apart from the midpoint. At a distance of 0 the parameter goes the way `home`
/// (its base to its end in the dynamic block) does.
fn linear_points(base: Vec3, end: Vec3, dist: f64, from_midpoint: bool, home: Vec3) -> (Vec3, Vec3) {
    let u = unit_along(end - base, home);
    if from_midpoint {
        let mid = (base + end) * 0.5;
        (mid - u * (dist / 2.0), mid + u * (dist / 2.0))
    } else {
        (base, base + u * dist)
    }
}

/// `dir` as a unit vector, else `home`'s (a distance of 0 has no direction of its own), else X.
fn unit_along(dir: Vec3, home: Vec3) -> Vec3 {
    if dir.len() > 1e-12 {
        dir * (1.0 / dir.len())
    } else if home.len() > 1e-12 {
        home * (1.0 / home.len())
    } else {
        Vec3::new(1.0, 0.0, 0.0)
    }
}

/// The changes one property change makes, before actions run: parameter values by graph id.
#[derive(Default)]
struct Plan {
    set: BTreeMap<i32, Val>,
}

impl Plan {
    /// Set the value a lookup table cell gives property `property` of parameter `node` (block
    /// units; angles in radians, as AutoCAD writes them).
    fn cell(&mut self, m: &DynamicBlock, values: &BTreeMap<i32, Value>, node: i32, property: &str, cell: &str) -> Result<(), String> {
        let p = m.parameters.iter().find(|p| p.node == node).ok_or("A lookup table refers to a missing parameter.")?;
        let col = column(&p.kind, property).ok_or_else(|| format!("A lookup table sets {property}, which CADCraft can't change yet."))?;
        if col == Column::Text {
            self.set.insert(node, Val::Text(cell.to_string()));
            return Ok(());
        }
        let v =
            cell.trim().parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("A lookup table gives \"{cell}\" for {property}."))?;
        let Some(cur) = self.set.get(&node).cloned().or_else(|| current(m, values, node)) else { return Ok(()) };
        // A polar parameter's direction (along X when it has none).
        let along = |b: Vec3, e: Vec3| {
            let d = (e - b).xy();
            if d.len() > 1e-12 { d * (1.0 / d.len()) } else { Vec2::new(1.0, 0.0) }
        };
        let now = match (col, &p.kind, cur) {
            (Column::Distance, ParameterKind::Linear { from_midpoint, base: hb, end: he, .. }, Val::Points(b, e)) => {
                let (b2, e2) = linear_points(b, e, v, *from_midpoint, *he - *hb);
                Val::Points(b2, e2)
            }
            (Column::Distance, ParameterKind::Polar { .. }, Val::Points(b, e)) => Val::Points(b, b + (along(b, e) * v).to3(0.0)),
            (Column::Angle, ParameterKind::Rotation { base: hb, end: he, .. }, Val::Points(b, e)) => {
                Val::Points(b, rotation_end(b, e, (*hb, *he), v))
            }
            (Column::Angle, ParameterKind::Polar { .. }, Val::Points(b, e)) => {
                Val::Points(b, b + (Vec2::new(v.cos(), v.sin()) * (e - b).xy().len()).to3(0.0))
            }
            (Column::DistanceX, ParameterKind::Xy { .. }, Val::Points(b, e)) => Val::Points(b, Vec3::new(b.x + v, e.y, e.z)),
            (Column::DistanceY, ParameterKind::Xy { .. }, Val::Points(b, e)) => Val::Points(b, Vec3::new(e.x, b.y + v, e.z)),
            (Column::X, ParameterKind::Point { .. }, Val::Point(at)) => Val::Point(Vec3::new(m.base.x + v, at.y, at.z)),
            (Column::Y, ParameterKind::Point { .. }, Val::Point(at)) => Val::Point(Vec3::new(at.x, m.base.y + v, at.z)),
            // Its flip grip's record follows.
            (Column::Flip, ParameterKind::Flip { .. }, Val::Flip(b, e, _)) => {
                if let Some(g) = p.grips.first().filter(|g| **g != 0) {
                    self.set.insert(*g, Val::State(v != 0.0));
                }
                Val::Flip(b, e, v != 0.0)
            }
            _ => return Ok(()),
        };
        self.set.insert(node, now);
        Ok(())
    }

    /// Lookup parameter `node` set to `value`: every lookup table that sets it gives its row's
    /// inputs. A table without that value is left alone; none having it is an error.
    fn lookup(&mut self, m: &DynamicBlock, values: &BTreeMap<i32, Value>, node: i32, value: &str, skip: Option<usize>) -> Result<bool, String> {
        let mut found = false;
        for (i, a) in m.actions.iter().enumerate() {
            let ActionKind::Lookup { columns, rows } = &a.kind else { continue };
            if Some(i) == skip {
                continue;
            }
            let Some(out) = columns.iter().position(|c| c.lookup && c.node == node) else { continue };
            let Some(row) = rows.iter().find(|r| r.get(out).is_some_and(|v| v.trim().eq_ignore_ascii_case(value.trim()))) else { continue };
            found = true;
            for (c, cell) in columns.iter().zip(row) {
                self.cell(m, values, c.node, &c.property, cell)?;
            }
        }
        Ok(found)
    }

    /// After parameter `node` changed: a lookup table with it as an input whose inputs (with the
    /// new values) match a row gives its lookup value, and the lookup's other tables then set
    /// their inputs for that value (as AutoCAD does).
    fn chain(&mut self, m: &DynamicBlock, values: &BTreeMap<i32, Value>, node: i32) -> Result<(), String> {
        let read = |plan: &Plan, n: i32, prop: &str| -> Option<String> {
            let v = plan.set.get(&n).cloned().or_else(|| current(m, values, n))?;
            column_text(m, n, prop, &v)
        };
        for (i, a) in m.actions.iter().enumerate() {
            let ActionKind::Lookup { columns, rows } = &a.kind else { continue };
            if !columns.iter().any(|c| !c.lookup && c.node == node) {
                continue;
            }
            let Some(out) = columns.iter().position(|c| c.lookup) else { continue };
            let lookup_node = columns.get(out).map_or(0, |c| c.node);
            let hit = rows.iter().find(|r| {
                columns.iter().enumerate().filter(|(_, c)| !c.lookup).all(|(j, c)| match (r.get(j), read(self, c.node, &c.property)) {
                    (Some(cell), Some(v)) => same(cell, &v),
                    _ => false,
                })
            });
            if let Some(v) = hit.and_then(|r| r.get(out)).cloned() {
                self.set.insert(lookup_node, Val::Text(v.clone()));
                self.lookup(m, values, lookup_node, &v, Some(i))?;
            }
        }
        Ok(())
    }
}

/// What a lookup table column stands for: a text (visibility state, lookup value), a distance, an
/// angle (radians), an XY parameter's horizontal or vertical distance, a position's X or Y (from
/// the block's base point) or a flip state (0 or 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Column {
    Text,
    Distance,
    Angle,
    DistanceX,
    DistanceY,
    X,
    Y,
    Flip,
}

/// The column a lookup table property (as AutoCAD names them) is for a parameter of `kind`, when
/// CADCraft can set and read it.
pub(super) fn column(kind: &ParameterKind, property: &str) -> Option<Column> {
    Some(match (kind, property.to_ascii_lowercase().as_str()) {
        (ParameterKind::Lookup { .. }, "lookupstring") | (ParameterKind::Visibility { .. }, "visibilitystate") => Column::Text,
        (ParameterKind::Linear { .. } | ParameterKind::Polar { .. }, "updateddistance" | "distance") => Column::Distance,
        (ParameterKind::Rotation { .. } | ParameterKind::Polar { .. }, "updatedangle") => Column::Angle,
        (ParameterKind::Xy { .. }, "updateddistancex") => Column::DistanceX,
        (ParameterKind::Xy { .. }, "updateddistancey") => Column::DistanceY,
        (ParameterKind::Point { .. }, "updatedx") => Column::X,
        (ParameterKind::Point { .. }, "updatedy") => Column::Y,
        (ParameterKind::Flip { .. }, "updatedflip") => Column::Flip,
        _ => return None,
    })
}

/// Property `property` of parameter `node` with value `v`, as a lookup table cell writes it.
fn column_text(m: &DynamicBlock, node: i32, property: &str, v: &Val) -> Option<String> {
    let p = m.parameters.iter().find(|p| p.node == node)?;
    // From 0 to 2π, a full turn being none.
    let angle = |a: f64| {
        let a = a.rem_euclid(std::f64::consts::TAU);
        if std::f64::consts::TAU - a < 1e-9 { 0.0 } else { a }
    };
    let out = match (column(&p.kind, property)?, &p.kind, v) {
        (Column::Text, _, Val::Text(t)) => t.clone(),
        (Column::Distance, _, Val::Points(b, e)) => (*e - *b).len().to_string(),
        (Column::Angle, ParameterKind::Rotation { base: hb, end: he, .. }, Val::Points(b, e)) => {
            angle(rotation_angle(*b, *e, (*hb, *he))).to_string()
        }
        (Column::Angle, _, Val::Points(b, e)) => angle((*e - *b).xy().angle()).to_string(),
        (Column::DistanceX, _, Val::Points(b, e)) => (e.x - b.x).to_string(),
        (Column::DistanceY, _, Val::Points(b, e)) => (e.y - b.y).to_string(),
        (Column::X, _, Val::Point(at)) => (at.x - m.base.x).to_string(),
        (Column::Y, _, Val::Point(at)) => (at.y - m.base.y).to_string(),
        (Column::Flip, _, Val::Flip(_, _, f)) => i32::from(*f).to_string(),
        _ => return None,
    };
    Some(out)
}

/// Property `property` of parameter `node` on a reference with values `values`, as a lookup table
/// cell writes it.
pub(super) fn property_text(m: &DynamicBlock, values: &BTreeMap<i32, Value>, node: i32, property: &str) -> Option<String> {
    column_text(m, node, property, &current(m, values, node)?)
}

/// Whether table cell `cell` reads as `value` (numbers compare as numbers).
fn same(cell: &str, value: &str) -> bool {
    match (cell.trim().parse::<f64>(), value.trim().parse::<f64>()) {
        (Ok(a), Ok(b)) => (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0),
        _ => cell.trim().eq_ignore_ascii_case(value.trim()),
    }
}

/// A number typed for a property, in drawing units.
fn number(value: &str) -> Result<f64, String> {
    value.trim().parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("\"{value}\" is not a number."))
}

/// Set custom property `name` (as the Properties palette names it, any case) of dynamic block
/// reference `insert` to `value` (lengths and positions in drawing units, as Properties shows them).
pub fn set_property(d: &mut Drawing, insert: Handle, name: &str, value: &str) -> Result<(), String> {
    let r = reference(d, insert).ok_or("Not a dynamic block reference.")?;
    let m = dynamic_block(d, &r.definition).ok_or("Not a dynamic block reference.")?;
    let EntityKind::Insert(ins) = &d.entity(insert).ok_or("No such object.")?.kind else { return Err("Not a block reference.".into()) };
    let (sx, sy) = (ins.scale.x.abs().max(1e-12), ins.scale.y.abs().max(1e-12));
    let block_base = d.block(&r.definition).map(|b| b.base).unwrap_or_default();
    let want = name.trim();
    // A point parameter's position is two properties, "Position1 X" and "Position1 Y".
    let (label, axis) = match want.rsplit_once(' ') {
        Some((l, a)) if a.eq_ignore_ascii_case("X") || a.eq_ignore_ascii_case("Y") => (l, Some(a.eq_ignore_ascii_case("X"))),
        _ => (want, None),
    };
    let p = m
        .parameters
        .iter()
        .find(|p| {
            p.show_properties && p.kind.labels().iter().any(|l| l.eq_ignore_ascii_case(want) || (axis.is_some() && l.eq_ignore_ascii_case(label)))
        })
        .ok_or_else(|| format!("The reference has no property \"{name}\"."))?;
    // Which of a two-property parameter's properties it is: a polar parameter's distance or
    // angle, an XY parameter's horizontal or vertical distance.
    let second = p.kind.labels().iter().position(|l| l.eq_ignore_ascii_case(want)) == Some(1);
    let mut plan = Plan::default();
    match (&p.kind, axis) {
        (ParameterKind::Polar { values, angle_values, label, angle_label, .. }, _) => {
            let Some(Val::Points(b, e)) = current(&m, &r.values, p.node) else { return Err(format!("{name} has no points.")) };
            let (len, a) = ((e - b).len(), (e - b).xy().angle());
            let (len, a) = if second {
                // Typed as the drawing shows angles (from ANGBASE, clockwise when ANGDIR is 1).
                let a = allowed(angle_values, super::reference::angle_from_shown(d, number(value)?.to_radians()));
                if !a.is_finite() {
                    return Err(format!("\"{value}\" is not an angle for {angle_label}."));
                }
                (len, a)
            } else {
                let dist = allowed(values, number(value)? / sx);
                if !(dist > 0.0 && dist.is_finite()) {
                    return Err(format!("{label} must be more than 0."));
                }
                (dist, a)
            };
            plan.set.insert(p.node, Val::Points(b, b + Vec2::new(a.cos(), a.sin()).to3(0.0) * len));
            plan.chain(&m, &r.values, p.node)?;
        }
        (ParameterKind::Xy { x_values, y_values, x_label, y_label, .. }, _) => {
            let Some(Val::Points(b, e)) = current(&m, &r.values, p.node) else { return Err(format!("{name} has no points.")) };
            let (set, scale, label) = if second { (y_values, sy, y_label) } else { (x_values, sx, x_label) };
            let v = number(value)? / scale;
            // AutoCAD refuses a distance below the minimum rather than taking the minimum.
            if set.has_minimum() && v < set.minimum - 1e-9 {
                return Err(format!("{label} must be at least {}.", set.minimum * scale));
            }
            let v = allowed(set, v);
            let e2 = if second { Vec3::new(e.x, b.y + v, e.z) } else { Vec3::new(b.x + v, e.y, e.z) };
            // A tiny reference scale can take a finite number past the range: such an end point
            // would be saved but not read back as the parameter's points.
            if !(v.is_finite() && e2.is_finite()) {
                return Err(format!("\"{value}\" is too large for {label}."));
            }
            plan.set.insert(p.node, Val::Points(b, e2));
            plan.chain(&m, &r.values, p.node)?;
        }
        (ParameterKind::Visibility { states, label, .. }, _) => {
            let s = states.iter().find(|s| s.name.eq_ignore_ascii_case(value.trim())).ok_or_else(|| {
                format!("\"{value}\" is not a state of {label}: {}.", states.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "))
            })?;
            plan.set.insert(p.node, Val::Text(s.name.clone()));
            plan.chain(&m, &r.values, p.node)?;
        }
        (ParameterKind::Lookup { label, .. }, _) => {
            plan.set.insert(p.node, Val::Text(value.trim().to_string()));
            if !plan.lookup(&m, &r.values, p.node, value, None)? {
                return Err(format!("\"{value}\" is not a value of {label}."));
            }
        }
        // AutoCAD takes a distance of 0 (a value list can offer it), not one below.
        (ParameterKind::Linear { values, from_midpoint, base: hb, end: he, .. }, None) => {
            let typed = number(value)? / sx;
            if typed < 0.0 {
                return Err(format!("{name} can't be less than 0."));
            }
            let dist = allowed(values, typed);
            if !(dist >= 0.0 && dist.is_finite()) {
                return Err(format!("{name} can't be less than 0."));
            }
            let Some(Val::Points(b, e)) = current(&m, &r.values, p.node) else { return Err(format!("{name} has no points.")) };
            let (b2, e2) = linear_points(b, e, dist, *from_midpoint, *he - *hb);
            plan.set.insert(p.node, Val::Points(b2, e2));
            plan.chain(&m, &r.values, p.node)?;
        }
        (ParameterKind::Point { .. }, Some(is_x)) => {
            let Some(Val::Point(at)) = current(&m, &r.values, p.node) else { return Err(format!("{name} has no position.")) };
            let v = number(value)?;
            let at = if is_x { Vec3::new(block_base.x + v / sx, at.y, at.z) } else { Vec3::new(at.x, block_base.y + v / sy, at.z) };
            plan.set.insert(p.node, Val::Point(at));
            plan.chain(&m, &r.values, p.node)?;
        }
        // An angle in degrees, as Properties shows it, snapped to the parameter's values.
        (ParameterKind::Rotation { base: hb, end: he, values, label, .. }, None) => {
            // Typed as the drawing shows angles (from ANGBASE, clockwise when ANGDIR is 1).
            let typed = super::reference::angle_from_shown(d, number(value)?.to_radians());
            let a = allowed(values, typed);
            if !a.is_finite() {
                return Err(format!("\"{value}\" is not an angle for {label}."));
            }
            let Some(Val::Points(b, e)) = current(&m, &r.values, p.node) else { return Err(format!("{name} has no points.")) };
            plan.set.insert(p.node, Val::Points(b, rotation_end(b, e, (*hb, *he), a)));
            plan.chain(&m, &r.values, p.node)?;
        }
        // A state by name (or 0 / 1); its flip grip's record follows.
        (ParameterKind::Flip { states, label, .. }, None) => {
            let v = value.trim();
            let flipped = if v.eq_ignore_ascii_case(&states[1]) || v == "1" {
                true
            } else if v.eq_ignore_ascii_case(&states[0]) || v == "0" {
                false
            } else {
                return Err(format!("\"{value}\" is not a state of {label}: {}, {}.", states[0], states[1]));
            };
            let Some(Val::Flip(b, e, _)) = current(&m, &r.values, p.node) else { return Err(format!("{name} has no reflection line.")) };
            plan.set.insert(p.node, Val::Flip(b, e, flipped));
            if let Some(g) = p.grips.first().filter(|g| **g != 0) {
                plan.set.insert(*g, Val::State(flipped));
            }
            plan.chain(&m, &r.values, p.node)?;
        }
        _ => return Err(format!("CADCraft can't change {name} yet.")),
    }
    apply(d, insert, &r.definition, &r.values, &plan.set, p.node)
}

/// Drag grip `part` of parameter `node` of dynamic block reference `insert` to `to` (drawing
/// coordinates), as AutoCAD's dynamic grips do: a distance's end grip (or base grip) changes the
/// distance by the drag along the parameter, snapped to its value set (both ends move when the
/// distance is measured from its midpoint); a position grip moves the position. The actions and
/// lookups follow as for [`set_property`].
pub fn drag_grip(d: &mut Drawing, insert: Handle, node: i32, part: super::GripPart, to: Vec2) -> Result<(), String> {
    use super::GripPart;
    if !to.is_finite() {
        return Err("Invalid point.".into());
    }
    let r = reference(d, insert).ok_or("Not a dynamic block reference.")?;
    let m = dynamic_block(d, &r.definition).ok_or("Not a dynamic block reference.")?;
    let EntityKind::Insert(ins) = &d.entity(insert).ok_or("No such object.")?.kind else { return Err("Not a block reference.".into()) };
    let base = d.block(&r.definition).map(|b| b.base.xy()).unwrap_or_default();
    let q = ins.transform(base).inverse().ok_or("The reference has a zero scale.")?.apply(to);
    let p = m.parameters.iter().find(|p| p.node == node).ok_or("The reference has no such parameter.")?;
    if matches!(p.kind, ParameterKind::Alignment { .. }) {
        return align_grip(d, insert, node, to, None);
    }
    let mut plan = Plan::default();
    match (&p.kind, part) {
        (ParameterKind::Linear { values, from_midpoint, label, base: hb, end: he, .. }, GripPart::Base | GripPart::End) => {
            let Some(Val::Points(b, e)) = current(&m, &r.values, node) else { return Err(format!("{label} has no points.")) };
            let u = unit_along(e - b, *he - *hb);
            let q = Vec3::new(q.x, q.y, b.z);
            let raw = if *from_midpoint {
                2.0 * (q - (b + e) * 0.5).dot(u).abs()
            } else if part == GripPart::End {
                (q - b).dot(u)
            } else {
                (e - q).dot(u)
            };
            let dist = allowed(values, raw);
            if !(raw > 0.0 && dist > 0.0 && dist.is_finite()) {
                return Err(format!("{label} must be more than 0."));
            }
            let (b2, e2) = match (from_midpoint, part) {
                (true, _) => linear_points(b, e, dist, true, u),
                (false, GripPart::Base) => (e - u * dist, e),
                (false, _) => (b, b + u * dist),
            };
            plan.set.insert(node, Val::Points(b2, e2));
        }
        (ParameterKind::Point { label, .. }, GripPart::At) => {
            let Some(Val::Point(at)) = current(&m, &r.values, node) else { return Err(format!("{label} has no position.")) };
            plan.set.insert(node, Val::Point(Vec3::new(q.x, q.y, at.z)));
        }
        // The end grip goes where it is dragged (its distance snapped to the value set); the base
        // grip moves the base, keeping the end.
        (ParameterKind::Polar { values, angle_values, label, .. }, GripPart::Base | GripPart::End) => {
            let Some(Val::Points(b, e)) = current(&m, &r.values, node) else { return Err(format!("{label} has no points.")) };
            let q3 = Vec3::new(q.x, q.y, b.z);
            let (b2, e2) = if part == GripPart::Base {
                (q3, e)
            } else {
                let raw = (q3 - b).len();
                let dist = allowed(values, raw);
                if !(raw > 1e-12 && dist > 0.0 && dist.is_finite()) {
                    return Err(format!("{label} must be more than 0."));
                }
                // The angle snaps to its own value set too, as typing it does (in a full turn from
                // the block's +X); without one, the end goes where it is dragged.
                let a = allowed(angle_values, (q3 - b).xy().angle().rem_euclid(std::f64::consts::TAU));
                if !a.is_finite() {
                    return Err(format!("{label} has no direction there."));
                }
                (b, b + Vec2::new(a.cos(), a.sin()).to3(0.0) * dist)
            };
            plan.set.insert(node, Val::Points(b2, e2));
        }
        // Each grip sets the coordinates it stands for: the base's or the end's, or the base's X
        // with the end's Y (and the other way round) at the two other corners. A distance below a
        // value set's minimum is refused, as AutoCAD refuses it.
        (ParameterKind::Xy { x_values, y_values, x_label, y_label, .. }, _) => {
            let Some(Val::Points(b, e)) = current(&m, &r.values, node) else { return Err(format!("{x_label} has no points.")) };
            let (mut b2, mut e2) = (b, e);
            match part {
                GripPart::Base => (b2.x, b2.y) = (q.x, q.y),
                GripPart::End => (e2.x, e2.y) = (q.x, q.y),
                GripPart::BaseXEndY => (b2.x, e2.y) = (q.x, q.y),
                GripPart::BaseYEndX => (e2.x, b2.y) = (q.x, q.y),
                GripPart::At => return Err("That grip can't be dragged.".into()),
            }
            let fit = |set: &super::ValueSet, v: f64, label: &str| {
                if set.has_minimum() && v < set.minimum - 1e-9 {
                    Err(format!("{label} must be at least {}.", set.minimum))
                } else {
                    Ok(allowed(set, v))
                }
            };
            let (dx, dy) = (fit(x_values, e2.x - b2.x, x_label)?, fit(y_values, e2.y - b2.y, y_label)?);
            // The moved point keeps the snapped distances from the one that stays.
            if matches!(part, GripPart::Base) {
                (b2.x, b2.y) = (e2.x - dx, e2.y - dy);
            } else if matches!(part, GripPart::End) {
                (e2.x, e2.y) = (b2.x + dx, b2.y + dy);
            } else if part == GripPart::BaseXEndY {
                (b2.x, e2.y) = (e2.x - dx, b2.y + dy);
            } else {
                (e2.x, b2.y) = (b2.x + dx, e2.y - dy);
            }
            plan.set.insert(node, Val::Points(b2, e2));
        }
        // The angle from the base to the point, snapped to the parameter's values.
        (ParameterKind::Rotation { base: hb, end: he, values, label, .. }, GripPart::End) => {
            let Some(Val::Points(b, e)) = current(&m, &r.values, node) else { return Err(format!("{label} has no points.")) };
            let q3 = Vec3::new(q.x, q.y, b.z);
            if (q3 - b).len() < 1e-12 {
                return Err(format!("{label} needs a point away from its base."));
            }
            // The grip is where its grip object is, which can be off the radius' end: the
            // cursor turns the grip, so the angle is the cursor's less that offset.
            let offset = p
                .grips
                .get(1)
                .and_then(|id| m.grip_points.iter().find(|(g, _)| g == id))
                .map(|(_, g)| rotation_angle(*hb, *g, (*hb, *he)))
                .filter(|_| (*he - *hb).len() > 1e-12)
                .unwrap_or(0.0);
            let a = allowed(values, (rotation_angle(b, q3, (*hb, *he)) - offset).rem_euclid(std::f64::consts::TAU));
            plan.set.insert(node, Val::Points(b, rotation_end(b, e, (*hb, *he), a)));
        }
        _ => return Err("That grip can't be dragged.".into()),
    }
    plan.chain(&m, &r.values, node)?;
    apply(d, insert, &r.definition, &r.values, &plan.set, node)
}

/// Drag the grip of alignment parameter `node` of dynamic block reference `insert` to `to`
/// (drawing coordinates), as AutoCAD does: with `near`, the nearest point of an object at the
/// cursor and the object's direction there, the reference moves so the parameter's base point is
/// on that point and turns so the parameter's direction (base to end) runs along the object, its
/// right-hand side toward the cursor (toward where the grip was when the cursor is on the object);
/// without, the base point just follows the cursor. Only the reference's position and rotation
/// change (AutoCAD records no value for it).
pub fn align_grip(d: &mut Drawing, insert: Handle, node: i32, to: Vec2, near: Option<(Vec2, Vec2)>) -> Result<(), String> {
    if !to.is_finite() || near.is_some_and(|(at, along)| !(at.is_finite() && along.is_finite())) {
        return Err("Invalid point.".into());
    }
    let r = reference(d, insert).ok_or("Not a dynamic block reference.")?;
    let m = dynamic_block(d, &r.definition).ok_or("Not a dynamic block reference.")?;
    let EntityKind::Insert(ins) = &d.entity(insert).ok_or("No such object.")?.kind else { return Err("Not a block reference.".into()) };
    let p = m.parameters.iter().find(|p| p.node == node).ok_or("The reference has no such parameter.")?;
    if !matches!(p.kind, ParameterKind::Alignment { .. }) {
        return Err("That isn't an alignment grip.".into());
    }
    let Some(Val::Points(b, e)) = current(&m, &r.values, node) else { return Err("The alignment has no points.".into()) };
    let base = d.block(&r.definition).map(|b| b.base.xy()).unwrap_or_default();
    let xf = ins.transform(base);
    let (wb, way) = (xf.apply(b.xy()), xf.apply(e.xy()) - xf.apply(b.xy()));
    let (at, turn) = match near {
        Some((at, along)) if along.len() > 1e-12 && way.len() > 1e-12 => {
            let u = along * (1.0 / along.len());
            let side = if (to - at).len() > 1e-9 { to - at } else { wb - at };
            let dir = if Vec2::new(u.y, -u.x).dot(side) < 0.0 { u * -1.0 } else { u };
            (at, dir.angle() - way.angle())
        }
        Some((at, _)) => (at, 0.0),
        None => (to, 0.0),
    };
    let t = Mat3::rotate_about(wb, turn).then(Mat3::translate(at - wb));
    if !(turn.is_finite() && t.apply(Vec2::ZERO).is_finite()) {
        return Err("Invalid point.".into());
    }
    d.modify_entity(insert, |e| e.kind.transform(&t)).map_err(|e| e.to_string())
}

/// Most stops one grip shows.
const MAX_STOPS: usize = 200;

/// The values a value set stops at, for tick marks: its list, or each increment from its minimum
/// to its maximum (to `open_to` without a maximum). None for a value set that takes any value.
fn stops(set: &super::ValueSet, open_to: f64) -> Vec<f64> {
    let within = |v: f64| {
        v.is_finite() && (!set.has_minimum() || v >= set.minimum - 1e-9) && (!set.has_maximum() || set.maximum <= 0.0 || v <= set.maximum + 1e-9)
    };
    if set.is_list() {
        return set.list.iter().copied().filter(|v| within(*v)).take(MAX_STOPS).collect();
    }
    if !(set.has_increment() && set.increment > 0.0 && set.increment.is_finite()) {
        return Vec::new();
    }
    let from = if set.has_minimum() { set.minimum } else { 0.0 };
    let to = if set.has_maximum() && set.maximum > 0.0 { set.maximum } else { open_to };
    (0..MAX_STOPS).map(|k| from + k as f64 * set.increment).take_while(|v| *v <= to + 1e-9).filter(|v| within(*v)).collect()
}

/// Where grip `part` of parameter `node` of dynamic block reference `insert` can stop when its
/// parameter's values are a list or go by an increment, as AutoCAD marks them while the grip is
/// dragged: each stop's point and the way the grip travels there (unit vectors, drawing
/// coordinates). Empty when the grip goes anywhere.
pub fn grip_stops(d: &Drawing, insert: Handle, node: i32, part: super::GripPart) -> Vec<(Vec2, Vec2)> {
    use super::GripPart;
    let Some(r) = reference(d, insert) else { return Vec::new() };
    let Some(m) = dynamic_block(d, &r.definition) else { return Vec::new() };
    let Some(EntityKind::Insert(ins)) = d.entity(insert).map(|e| &e.kind) else { return Vec::new() };
    let Some(p) = m.parameters.iter().find(|p| p.node == node) else { return Vec::new() };
    let Some(Val::Points(b, e)) = current(&m, &r.values, node) else { return Vec::new() };
    let len = (e - b).len();
    if len < 1e-12 {
        return Vec::new();
    }
    let u = (e - b) * (1.0 / len);
    // In the block: (point, travel direction).
    let local: Vec<(Vec3, Vec3)> = match (&p.kind, part) {
        (ParameterKind::Linear { values, from_midpoint, .. }, GripPart::Base | GripPart::End) => {
            let mid = (b + e) * 0.5;
            stops(values, 2.0 * len)
                .into_iter()
                .filter(|v| *v > 0.0)
                .map(|v| match (from_midpoint, part) {
                    (true, GripPart::Base) => (mid - u * (v / 2.0), u * -1.0),
                    (true, _) => (mid + u * (v / 2.0), u),
                    (false, GripPart::Base) => (e - u * v, u * -1.0),
                    (false, _) => (b + u * v, u),
                })
                .collect()
        }
        // A full turn is where no turn is.
        // Where the grip is at each angle: its grip object can be off the radius' end, by an
        // angle and at a distance of its own.
        (ParameterKind::Rotation { base: hb, end: he, values, .. }, GripPart::End) => {
            let g = p.grips.get(1).and_then(|id| m.grip_points.iter().find(|(gi, _)| gi == id)).map(|(_, g)| *g);
            let home = (*he - *hb).len();
            let (offset, reach) = match g {
                Some(g) if home > 1e-12 && (g - *hb).len() > 1e-12 => (rotation_angle(*hb, g, (*hb, *he)), (g - *hb).len() * len / home),
                _ => (0.0, len),
            };
            let reach_end = b + u * reach;
            stops(values, std::f64::consts::TAU)
                .into_iter()
                .filter(|a| *a < std::f64::consts::TAU - 1e-9)
                .map(|a| {
                    let at = rotation_end(b, reach_end, (*hb, *he), a + offset);
                    let radial = (at - b).xy();
                    (at, radial.perp().to3(0.0))
                })
                .collect()
        }
        _ => Vec::new(),
    };
    let base = d.block(&r.definition).map(|b| b.base.xy()).unwrap_or_default();
    let xf = ins.transform(base);
    local
        .into_iter()
        .filter_map(|(at, way)| {
            let (p, ahead) = (xf.apply(at.xy()), xf.apply(at.xy() + way.xy()));
            let dir = ahead - p;
            (dir.len() > 1e-12 && p.is_finite()).then(|| (p, dir * (1.0 / dir.len())))
        })
        .collect()
}

/// The change of each parameter value an action can follow, by parameter graph id and the
/// connection's name ("EndXDelta", "XDelta"…), from `old` and `new` values.
fn delta(old: &Val, new: &Val, connection: &str) -> f64 {
    let c = connection.to_ascii_lowercase();
    let pick = |v: Vec3| if c.contains('x') { v.x } else { v.y };
    match (old, new) {
        (Val::Point(a), Val::Point(b)) => pick(*b - *a),
        (Val::Points(ab, ae), Val::Points(bb, be)) => {
            if c.starts_with("base") || c.starts_with("updatedbase") {
                pick(*bb - *ab)
            } else {
                pick(*be - *ae)
            }
        }
        _ => 0.0,
    }
}

/// Move entity `e` by `v`: the listed vertices of a line, polyline or wipeout, the listed ends of
/// an arc (0 its start, 1 its end), else the whole object.
fn move_entity(e: &mut Entity, vertices: Option<&[i32]>, v: Vec2) {
    match (&mut e.kind, vertices) {
        (EntityKind::Arc(a), Some(idx)) => stretch_arc(a, idx.contains(&0), idx.contains(&1), v),
        (EntityKind::LwPolyline(pl), Some(idx)) => {
            for i in idx {
                if let Some(p) = usize::try_from(*i).ok().and_then(|i| pl.vertices.get_mut(i)) {
                    p.p += v;
                }
            }
        }
        (EntityKind::Wipeout(w), Some(idx)) => {
            for i in idx {
                if let Some(p) = usize::try_from(*i).ok().and_then(|i| w.boundary.get_mut(i)) {
                    *p += v;
                }
            }
        }
        (EntityKind::Line(l), Some(idx)) => {
            for i in idx {
                match i {
                    0 => l.a = l.a + v.to3(0.0),
                    1 => l.b = l.b + v.to3(0.0),
                    _ => {}
                }
            }
        }
        _ => e.kind.transform(&Mat3::translate(v)),
    }
}

/// Move the start and/or the end of arc `a` by `v`, keeping its height over its chord, as AutoCAD
/// 2024 stretches an arc one of whose ends is in the frame. Both ends move it whole. An arc whose
/// new ends would meet, or that would come out too flat to be an arc, is left where it was.
fn stretch_arc(a: &mut crate::Arc, start: bool, end: bool, v: Vec2) {
    let c = a.center.xy();
    let (s, e) = (Vec2::polar(c, a.radius, a.start), Vec2::polar(c, a.radius, a.end));
    match (start, end) {
        (true, true) => a.center = a.center + v.to3(0.0),
        (false, false) => {}
        _ => {
            let (s2, e2) = (if start { s + v } else { s }, if end { e + v } else { e });
            // The height over the chord is half the chord times the bulge, tan(sweep / 4).
            let height = s.dist(e) * 0.5 * (cadcraft_geom::ccw_sweep(a.start, a.end) / 4.0).tan();
            let chord = s2.dist(e2);
            if let Some((g, _)) = (chord > 0.0).then(|| cadcraft_geom::bulge_to_arc(s2, e2, 2.0 * height / chord)).flatten() {
                *a = crate::Arc { center: Vec3::new(g.center.x, g.center.y, a.center.z), radius: g.radius, start: g.start, end: g.end };
            }
        }
    }
}

/// Most points of a stretch frame whose objects' points are tested against it one by one. A frame
/// is two corners or a short polygon; testing every point of every object against every edge of a
/// longer one would grow with their product, so the action's own vertex lists are used instead.
const MAX_FRAME_POINTS: usize = 1000;

/// The indices of `points` inside stretch frame `frame`, or `None` when none is: an object the
/// action selects that lies outside its frame moves whole.
fn inside(frame: &[Vec2], points: impl Iterator<Item = Vec2>) -> Option<Vec<i32>> {
    let idx: Vec<i32> = points.enumerate().filter(|(_, p)| in_frame(frame, *p)).filter_map(|(i, _)| i32::try_from(i).ok()).collect();
    (!idx.is_empty()).then_some(idx)
}

/// The distance from `p` to the segment `a`-`b`, however short (`Line::dist` takes one shorter than
/// `EPS` for its first point). It is measured from `a`, so a short segment far from the origin keeps
/// the digits rounding there would drop.
fn segment_dist(a: Vec2, b: Vec2, p: Vec2) -> f64 {
    let d = b - a;
    let w = p - a;
    let l2 = d.len2();
    let t = if l2 > 0.0 { (w.dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (w - d * t).len()
}

/// Whether point `p` lies inside a stretch frame (two corners, or a polygon). A point on its edge is
/// inside, for a polygon as for two corners: within a billionth of the edge's length of it.
fn in_frame(frame: &[Vec2], p: Vec2) -> bool {
    match frame {
        [a, b] => p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y),
        f if f.len() >= 3 => {
            let mut inside = false;
            let mut j = f.len() - 1;
            for i in 0..f.len() {
                let (Some(pi), Some(pj)) = (f.get(i), f.get(j)) else { break };
                if segment_dist(*pj, *pi, p) <= 1e-9 * pi.dist(*pj) {
                    return true;
                }
                if (pi.y > p.y) != (pj.y > p.y) && p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y) + pi.x {
                    inside = !inside;
                }
                j = i;
            }
            inside
        }
        _ => true,
    }
}

/// An attribute or attribute definition's key among a list of them: its tag (any case) and how
/// many before it in `seen` had that tag.
fn nth_key(seen: &mut HashMap<String, usize>, tag: &str) -> (String, usize) {
    let tag = tag.to_ascii_uppercase();
    let n = seen.entry(tag.clone()).or_insert(0);
    let key = (tag, *n);
    *n = n.saturating_add(1);
    key
}

/// What the actions of one change read (the dynamic block, the parameters' values and the change)
/// and what they write: the values they carry along (`new`, starting from the change) and what
/// happens to each copied object (`moves`).
struct ActionRun<'a> {
    m: &'a DynamicBlock,
    /// The dynamic block's own objects: a stretch moves the points of each that lie in its frame
    /// where the block has them.
    def: &'a Block,
    values: &'a BTreeMap<i32, Value>,
    set: &'a BTreeMap<i32, Val>,
    param_of: HashMap<Handle, i32>,
    /// The reference's copy of each of the dynamic block's objects.
    copy_map: &'a HashMap<Handle, Handle>,
    /// The dynamic block's objects whose copies the reference's flips mirror (see
    /// [`flipped_objects`]).
    flipped: HashSet<Handle>,
    new: BTreeMap<i32, Val>,
    moves: HashMap<Handle, Vec<Op>>,
}

impl ActionRun<'_> {
    fn copy_of(&self, dh: &Handle) -> Option<Handle> {
        self.copy_map.get(dh).copied()
    }

    /// Whether copy `c` of the dynamic block's object `h` is mirrored from it where a move queued
    /// for it now finds it: by the reference's flips, and by each mirror queued for it so far.
    fn mirrored(&self, h: &Handle, c: Handle) -> bool {
        let queued = self.moves.get(&c).map_or(0, |ops| ops.iter().filter(|op| matches!(op, Op::Transform(t) if t.is_mirroring())).count());
        self.flipped.contains(h) != (queued % 2 == 1)
    }

    /// The value of parameter `node` so far: carried along by an action already, else the
    /// reference's.
    fn value_of(&self, node: i32) -> Option<Val> {
        carried(self.m, self.values, &self.new, node)
    }

    /// Action `a`, when one of its connections follows a parameter the change sets.
    fn action(&mut self, a: &super::Action) -> Result<(), String> {
        if !a.connections.iter().any(|(n, _)| self.set.contains_key(n)) {
            return Ok(());
        }
        match (transform_of(self.m, self.values, self.set, a)?, &a.kind) {
            (Some(t), _) => self.transform(a, t),
            (None, ActionKind::PolarStretch { .. }) => self.polar_stretch(a),
            (None, _) => self.stretch(a),
        }
        Ok(())
    }

    /// Arrays, made again from the first copy of each arrayed object for the parameter's value now
    /// (whatever changed): the copy follows the parameter's base point, the others repeat it. The
    /// offsets of each arrayed object's other copies, by the object's copy in the reference.
    fn arrays(&mut self) -> Result<HashMap<Handle, Vec<Vec2>>, String> {
        let mut arrays: HashMap<Handle, Vec<Vec2>> = HashMap::new();
        // Copies the arrays make so far: the budget is taken before each copy's offsets are kept,
        // so many objects in a large array are refused before their offsets are held.
        let mut total = 0usize;
        for a in &self.m.actions {
            let ActionKind::Array { column, row } = a.kind else { continue };
            let Some((node, _)) = a.connections.first() else { continue };
            let Some(p) = self.m.parameters.iter().find(|p| p.node == *node) else { continue };
            let (Some(Val::Points(was, _)), Some(Val::Points(b, e))) = (current(self.m, self.values, *node), self.value_of(*node)) else {
                continue;
            };
            let offsets = array_offsets(&p.kind, b, e, column, row)?;
            let shift = (b - was).xy();
            for h in a.selection.iter().filter(|h| !self.param_of.contains_key(h)) {
                let Some(c) = self.copy_of(h) else { continue };
                if shift.x != 0.0 || shift.y != 0.0 {
                    self.moves.entry(c).or_default().push(Op::Move(None, shift));
                }
                keep_array(&mut arrays, &mut total, c, &offsets)?;
            }
        }
        Ok(arrays)
    }

    /// A base point parameter the actions moved: AutoCAD keeps it at the block's base point, so the
    /// block's objects and parameters move back by its move, and the reference's insertion point
    /// moves forward by it (the returned move: the reference stays where it was, but for what the
    /// actions changed). (A fixed base point of a rotate or scale action stays where the dynamic
    /// block has it.)
    fn rebase(&mut self, src: &Block) -> Vec2 {
        let mut rebase = Vec2::ZERO;
        if let Some(p) = self.m.parameters.iter().find(|p| matches!(p.kind, ParameterKind::BasePoint { .. }))
            && let (Some(Val::Point(was)), Some(Val::Point(now))) = (current(self.m, self.values, p.node), self.new.get(&p.node).cloned())
        {
            let v = (now - was).xy();
            if v.len() > 1e-12 && v.is_finite() {
                rebase = v;
                self.new.insert(p.node, Val::Point(was));
            }
        }
        if rebase == Vec2::ZERO {
            return rebase;
        }
        for e in src.entities.iter() {
            self.moves.entry(e.handle).or_default().push(Op::Move(None, rebase * -1.0));
        }
        let back = |q: Vec3| q - rebase.to3(0.0);
        for p in self.m.parameters.iter().filter(|p| !matches!(p.kind, ParameterKind::BasePoint { .. })) {
            // A visibility or lookup grip goes back too (its carried position).
            let Some(now) = self.value_of(p.node).and_then(|v| moved(v, back)) else { continue };
            self.new.insert(p.node, now);
        }
        rebase
    }

    /// A rotate, flip or scale action turns, mirrors or scales its objects, and carries the
    /// parameters in its selection the same way. A handle the selection repeats is handled once
    /// (twice would turn or scale it twice, or mirror it back).
    fn transform(&mut self, a: &super::Action, t: Mat3) {
        let mut handled: HashSet<Handle> = HashSet::new();
        for h in &a.selection {
            if !handled.insert(*h) {
                continue;
            }
            if let Some(node) = self.param_of.get(h).copied() {
                if self.set.contains_key(&node) {
                    continue;
                }
                let Some(cur) = self.value_of(node) else { continue };
                let now = moved(cur.clone(), |q| t.apply(q.xy()).to3(q.z)).unwrap_or(cur);
                self.new.insert(node, now);
            } else if let Some(c) = self.copy_of(h) {
                self.moves.entry(c).or_default().push(Op::Transform(t));
            }
        }
    }

    /// A polar stretch action turns its objects about its parameter's base point and moves the
    /// ones in its frame after the turn, and carries the parameters in its selection. The objects it
    /// only turns (`rotate_only`) are not also stretched.
    fn polar_stretch(&mut self, a: &super::Action) {
        let ActionKind::PolarStretch { frame, vertices, rotate_only, multiplier, angle_offset } = &a.kind else { return };
        let Some((turn, v)) = polar_stretch(self.m, self.values, self.set, a, *multiplier, *angle_offset) else { return };
        // As for stretch actions: vertex lists indexed once, a repeated handle handled once.
        let vtx_by_handle: HashMap<Handle, &Vec<i32>> = vertices.iter().rev().map(|(vh, i)| (*vh, i)).collect();
        let mut handled: HashSet<Handle> = HashSet::new();
        for h in &a.selection {
            if !handled.insert(*h) {
                continue;
            }
            if let Some(node) = self.param_of.get(h).copied() {
                // Its points turn, and the ones in the frame (where the dynamic block has them)
                // follow the distance.
                if self.set.contains_key(&node) {
                    continue;
                }
                let Some(cur) = self.value_of(node) else { continue };
                let home = current(self.m, &BTreeMap::new(), node);
                let at = located(self.m, &BTreeMap::new(), node);
                self.new.insert(node, turned_and_shifted(cur, (home, at), frame, (turn, v)));
                continue;
            }
            let Some(c) = self.copy_of(h) else { continue };
            // A wipeout's or arc's stored list isn't measured (see `stretch`): it moves whole after
            // the turn, as before.
            let idx = match self.def.entities.get(*h).map(|e| &e.kind) {
                Some(EntityKind::Wipeout(_) | EntityKind::Arc(_)) => None,
                _ => vtx_by_handle.get(h).map(|i| (*i).clone()),
            };
            let ops = self.moves.entry(c).or_default();
            ops.push(Op::Transform(turn));
            ops.push(Op::Move(idx, v));
        }
        // Objects only turned (an object also in the selection is stretched, as AutoCAD does).
        for h in rotate_only.iter().filter(|h| !handled.contains(h) && !self.param_of.contains_key(h)).collect::<HashSet<_>>() {
            if let Some(c) = self.copy_of(h) {
                self.moves.entry(c).or_default().push(Op::Transform(turn));
            }
        }
    }

    /// A stretch or move action moves its objects (the vertices of a stretch's frame) by the change
    /// of its two connections, and carries the parameters in its selection.
    fn stretch(&mut self, a: &super::Action) {
        let (mult, angle, frame, vertices): (f64, f64, &[Vec2], &[(Handle, Vec<i32>)]) = match &a.kind {
            ActionKind::Stretch { frame, vertices, multiplier, angle_offset } => (*multiplier, *angle_offset, frame, vertices),
            ActionKind::Move { multiplier, angle_offset } => (*multiplier, *angle_offset, &[], &[]),
            _ => return,
        };
        // The two connections give the change in x and y.
        let comp = |i: usize| {
            a.connections.get(i).map_or(0.0, |(n, conn)| match (self.set.get(n), current(self.m, self.values, *n)) {
                (Some(nv), Some(ov)) => delta(&ov, nv, conn),
                _ => 0.0,
            })
        };
        // A zero multiplier would move nothing. AutoCAD 2024 moves such an action by the
        // parameter's change and leaves its angle offset out (measured on a stretch action written
        // with multiplier 0, angle offset 1 and group 280 = 1).
        let (mult, angle) = if mult == 0.0 { (1.0, 0.0) } else { (mult, angle) };
        let v = Vec2::new(comp(0), comp(1)).rotate(angle) * mult;
        if !(v.x.is_finite() && v.y.is_finite()) || (v.x == 0.0 && v.y == 0.0) {
            return;
        }
        // Index this action's vertex lists by handle once, and skip handles already handled in
        // this action's selection, so a selection that repeats a handle does not re-scan the
        // vertex list and re-clone its index vector per occurrence (CWE-400).
        let vtx_by_handle: HashMap<Handle, &Vec<i32>> = vertices.iter().rev().map(|(vh, i)| (*vh, i)).collect();
        // Whether the frame (two corners or a polygon) is tested point by point.
        let framed = (2..=MAX_FRAME_POINTS).contains(&frame.len());
        let mut handled: HashSet<Handle> = HashSet::new();
        for h in &a.selection {
            if !handled.insert(*h) {
                continue;
            }
            if let Some(node) = self.param_of.get(h).copied() {
                // A parameter in the selection is carried along: its points in the frame. Which
                // points are in it is decided where the dynamic block has them (AutoCAD evaluates
                // the actions from the block itself, so a point another action has moved out of
                // the frame still follows).
                if self.set.contains_key(&node) {
                    continue;
                }
                let Some(cur) = self.value_of(node) else { continue };
                let home = current(self.m, &BTreeMap::new(), node);
                let at = located(self.m, &BTreeMap::new(), node);
                self.new.insert(node, shifted(cur, (home, at), frame, v));
                continue;
            }
            let Some(c) = self.copy_of(h) else { continue };
            // The points of a line, polyline, wipeout or arc that move are those inside the frame
            // where the dynamic block has them, all of them when none is, as AutoCAD 2024 moves them. It
            // doesn't go by the vertex lists the action stores, which a block from another program
            // can get wrong. A polyline's vertices are in its own plane: in the block's when its
            // extrusion is exactly along z (a mirrored one is read flipped into it). Any tilt, however
            // small, moves them by as much as the elevation times the tilt, so a tilted one keeps the
            // stored list. A wipeout's outline is read into the block's plane. An arc's ends move as
            // a polyline's vertices do (see `stretch_arc`); a copy mirrored from the dynamic block has
            // them the other way round (a mirror swaps an arc's start and end). When the frame can't
            // be tested, or an arc is tilted, a wipeout or arc moves whole, as before (their stored
            // lists aren't measured).
            let idx = match self.def.entities.get(*h).map(|e| (&e.kind, e.common.extrusion)) {
                Some((EntityKind::Line(l), _)) if framed => inside(frame, [l.a.xy(), l.b.xy()].into_iter()),
                Some((EntityKind::LwPolyline(pl), n)) if framed && n.x == 0.0 && n.y == 0.0 => inside(frame, pl.vertices.iter().map(|v| v.p)),
                Some((EntityKind::Wipeout(w), _)) if framed => inside(frame, w.boundary.iter().copied()),
                Some((EntityKind::Arc(a), n)) if framed && n.x == 0.0 && n.y == 0.0 => {
                    let o = a.center.xy();
                    let ends = inside(frame, [Vec2::polar(o, a.radius, a.start), Vec2::polar(o, a.radius, a.end)].into_iter());
                    if self.mirrored(h, c) { ends.map(|i| i.into_iter().map(|k| 1 - k).collect()) } else { ends }
                }
                Some((EntityKind::Wipeout(_) | EntityKind::Arc(_), _)) => None,
                _ => vtx_by_handle.get(h).map(|i| (*i).clone()),
            };
            self.moves.entry(c).or_default().push(Op::Move(idx, v));
        }
    }
}

/// The reference's copies by element tag: each copy's tag, and the first copy of each tag (an
/// arrayed object's copies all carry its tag; the first is the one the array starts from).
fn tags_of_copies(d: &Drawing, src: &Block) -> (HashMap<Handle, i64>, HashMap<i64, Handle>) {
    let tags = by_tag(d, src);
    let of_copy = tags.iter().map(|(t, h)| (*h, *t)).collect();
    let mut first: HashMap<i64, Handle> = HashMap::new();
    for (t, h) in tags {
        first.entry(t).or_insert(h);
    }
    (of_copy, first)
}

/// The earlier copies of arrayed objects (the arrays replace them).
fn earlier_copies(src: &Block, src_tag: &HashMap<Handle, i64>, arrays: &HashMap<Handle, Vec<Vec2>>) -> HashSet<Handle> {
    let arrayed_tags: HashSet<i64> = arrays.keys().filter_map(|h| src_tag.get(h)).copied().collect();
    src.entities
        .iter()
        .filter(|e| !arrays.contains_key(&e.handle) && src_tag.get(&e.handle).is_some_and(|t| arrayed_tags.contains(t)))
        .map(|e| e.handle)
        .collect()
}

/// A parameter value `cur` turned by `turn`, and carried by `v` where its points are in `frame`
/// (judged where the dynamic block has them, `home`), after a polar stretch.
fn turned_and_shifted(cur: Val, (home, located): (Option<Val>, Option<Vec3>), frame: &[Vec2], (turn, v): (Mat3, Vec2)) -> Val {
    let carry = |p: Vec3, at: Vec3| {
        let q = turn.apply(p.xy()).to3(p.z);
        if in_frame(frame, at.xy()) { q + v.to3(0.0) } else { q }
    };
    match (cur, home) {
        (Val::Point(p), Some(Val::Point(h))) => Val::Point(carry(p, h)),
        (Val::Point(p), _) => Val::Point(carry(p, p)),
        // A carried visibility or lookup grip: in the frame where the dynamic block has it.
        (Val::At(p, t), _) => Val::At(carry(p, located.unwrap_or(p)), t),
        (Val::Points(b, e), Some(Val::Points(hb, he))) => Val::Points(carry(b, hb), carry(e, he)),
        (Val::Points(b, e), _) => Val::Points(carry(b, b), carry(e, e)),
        (Val::Flip(b, e, f), Some(Val::Flip(hb, he, _))) => Val::Flip(carry(b, hb), carry(e, he), f),
        (Val::Flip(b, e, f), _) => Val::Flip(carry(b, b), carry(e, e), f),
        (t, _) => t,
    }
}

/// Parameter value `cur` carried by `v`: the points in `frame` (empty: all of them), judged where
/// the dynamic block has them (`home`), move.
fn shifted(cur: Val, (home, located): (Option<Val>, Option<Vec3>), frame: &[Vec2], v: Vec2) -> Val {
    let shift = |p: Vec3, at: Option<Vec3>| if frame.is_empty() || in_frame(frame, at.unwrap_or(p).xy()) { p + v.to3(0.0) } else { p };
    match (cur, home) {
        (Val::Point(p), Some(Val::Point(h))) => Val::Point(shift(p, Some(h))),
        (Val::Point(p), _) => Val::Point(shift(p, None)),
        (Val::At(p, t), _) => Val::At(shift(p, located), t),
        (Val::Points(b, e), Some(Val::Points(hb, he))) => Val::Points(shift(b, Some(hb)), shift(e, Some(he))),
        (Val::Points(b, e), _) => Val::Points(shift(b, None), shift(e, None)),
        (Val::Flip(b, e, f), Some(Val::Flip(hb, he, _))) => Val::Flip(shift(b, Some(hb)), shift(e, Some(he)), f),
        (Val::Flip(b, e, f), _) => Val::Flip(shift(b, None), shift(e, None), f),
        (t, _) => t,
    }
}

/// Give `insert` a new anonymous block with the plan's values applied (visibility states, and
/// the stretch and move actions of the changed parameters, with the parameters in their selections
/// carried along), and record the new values on it.
fn apply(
    d: &mut Drawing,
    insert: Handle,
    definition: &str,
    values: &BTreeMap<i32, Value>,
    set: &BTreeMap<i32, Val>,
    direct: i32,
) -> Result<(), String> {
    let m = dynamic_block(d, definition).ok_or("Not a dynamic block reference.")?;
    let EntityKind::Insert(ins) = &d.entity(insert).ok_or("No such object.")?.kind else { return Err("Not a block reference.".into()) };
    let ins = ins.clone();
    let def = d.block(definition).cloned().ok_or("The dynamic block is missing.")?;
    let src = d.block(&ins.block).cloned().ok_or("The reference's block is missing.")?;
    // The dynamic block's objects and the reference's copies of them, by element tag.
    let def_tags: HashMap<Handle, i64> = by_tag(d, &def).into_iter().map(|(t, h)| (h, t)).collect();
    let (src_tag, src_by_tag) = tags_of_copies(d, &src);
    let copy_map: HashMap<Handle, Handle> = def_tags.iter().filter_map(|(dh, tag)| Some((*dh, *src_by_tag.get(tag)?))).collect();
    let copy_of = |dh: &Handle| copy_map.get(dh).copied();
    // New values, starting from the change; actions add the parameters they carry along.
    let mut run = ActionRun {
        m: &m,
        def: &def,
        values,
        set,
        param_of: m.parameters.iter().map(|p| (p.handle, p.node)).collect(),
        copy_map: &copy_map,
        flipped: flipped_objects(&m, values),
        new: set.clone(),
        moves: HashMap::new(),
    };
    for a in &m.actions {
        run.action(a)?;
    }
    let arrays = run.arrays()?;
    let rebase = run.rebase(&src);
    let earlier = earlier_copies(&src, &src_tag, &arrays);
    let ActionRun { new, moves, .. } = run;
    // Visibility states.
    let mut shown: HashMap<Handle, bool> = HashMap::new();
    for (node, v) in &new {
        let (Some(ParameterKind::Visibility { controlled, states, .. }), Val::Text(state)) =
            (m.parameters.iter().find(|p| p.node == *node).map(|p| &p.kind), v)
        else {
            continue;
        };
        let visible: HashSet<Handle> =
            states.iter().find(|s| s.name.eq_ignore_ascii_case(state)).map(|s| s.visible.iter().copied().collect()).unwrap_or_default();
        for h in controlled {
            shown.insert(*h, visible.contains(h));
        }
    }
    let shown_copy: HashMap<Handle, bool> = shown.iter().filter_map(|(dh, v)| copy_of(dh).map(|c| (c, *v))).collect();
    // The new anonymous block.
    let name = d.anonymous_block_name("*U");
    // AutoCAD's anonymous copies have no units of their own.
    let mut b =
        Block { name: name.clone(), anonymous: true, xref_path: None, array: None, units: 0, entities: crate::EntityStore::new(), ..(*src).clone() };
    let mut copies: HashMap<Handle, Handle> = HashMap::new();
    for e in src.entities.iter().filter(|e| !earlier.contains(&e.handle)) {
        copies.insert(e.handle, d.new_handle());
    }
    // The array copies made of each object: (its copy in the reference, the new copy).
    let mut repeats: Vec<(Handle, Handle)> = Vec::new();
    // Each arrayed object's copies' handles, by place in its array, made before any copy is (in
    // the order the copies are made, so the handles are those they would get anyway): a repeated
    // associative hatch's loops name the copy of their outline at the same place.
    let mut repeat_handles: HashMap<(Handle, usize), Handle> = HashMap::new();
    for e in src.entities.iter().filter(|e| copies.contains_key(&e.handle) && !matches!(e.kind, EntityKind::AttDef(_))) {
        for k in 0..arrays.get(&e.handle).map_or(0, Vec::len) {
            repeat_handles.insert((e.handle, k), d.new_handle());
        }
    }
    // How each attribute definition moves, turns or mirrors (block coordinates): the reference's
    // attribute of that tag follows it, as AutoCAD moves it.
    let attrib_moves: HashMap<String, Mat3> = src
        .entities
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::AttDef(ad) => {
                let ops = moves.get(&e.handle)?;
                let t = ops.iter().fold(Mat3::IDENTITY, |acc, op| {
                    acc.then(match op {
                        Op::Move(_, v) => Mat3::translate(*v),
                        Op::Transform(t) => *t,
                    })
                });
                Some((ad.tag.to_ascii_uppercase(), t))
            }
            _ => None,
        })
        .collect();
    for e in src.entities.iter() {
        let Some(nh) = copies.get(&e.handle).copied() else { continue };
        let mut c: Entity = (**e).clone();
        c.handle = nh;
        // The copy's own xdata names the copy, not its original (as the kept data below does).
        for t in &mut c.common.xdata {
            if t.code == 1005 && Handle::parse_hex(&t.value) == Some(e.handle) {
                t.value = nh.hex();
            }
        }
        if let Some(v) = shown_copy.get(&e.handle) {
            c.common.visible = *v;
        }
        for op in moves.get(&e.handle).into_iter().flatten() {
            match op {
                Op::Move(idx, v) => move_entity(&mut c, idx.as_deref(), *v),
                // Text and attribute definitions keep reading as AutoCAD keeps them.
                Op::Transform(t) => match &mut c.kind {
                    EntityKind::Text(x) => carry_text(x, t),
                    EntityKind::AttDef(a) if a.multiline.is_none() => carry_text(&mut a.text, t),
                    k => k.transform(t),
                },
            }
        }
        if let EntityKind::Hatch(h) = &mut c.kind {
            for s in h.loops.iter_mut().flat_map(|l| &mut l.sources).chain(h.open_loops.iter_mut().flat_map(|l| &mut l.sources)) {
                *s = copies.get(s).copied().unwrap_or(*s);
            }
        }
        // An arrayed object's other copies (attribute definitions aren't repeated: the
        // reference has one attribute per tag), marked as AutoCAD marks them; the first isn't.
        let offsets = arrays.get(&e.handle).filter(|_| !matches!(c.kind, EntityKind::AttDef(_)));
        if offsets.is_some() {
            mark_repeat(&mut c.common.xdata, false);
        }
        let again: Vec<Entity> = offsets
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(k, v)| {
                let mut r = c.clone();
                r.handle = repeat_handles.get(&(e.handle, k)).copied().unwrap_or_else(|| d.new_handle());
                // A loop whose outline is repeated at this place follows that copy of it.
                if let (EntityKind::Hatch(h), EntityKind::Hatch(src_h)) = (&mut r.kind, &e.kind) {
                    let loops = h.loops.iter_mut().zip(&src_h.loops).map(|(l, sl)| (&mut l.sources, &sl.sources));
                    let open = h.open_loops.iter_mut().zip(&src_h.open_loops).map(|(l, sl)| (&mut l.sources, &sl.sources));
                    for (s, orig) in loops.chain(open).flat_map(|(s, orig)| s.iter_mut().zip(orig)) {
                        let same_place = arrays.get(orig).and_then(|o| o.get(k)) == Some(v);
                        if let Some(rh) = repeat_handles.get(&(*orig, k)).filter(|_| same_place) {
                            *s = *rh;
                        }
                    }
                }
                for t in &mut r.common.xdata {
                    if t.code == 1005 && Handle::parse_hex(&t.value) == Some(nh) {
                        t.value = r.handle.hex();
                    }
                }
                mark_repeat(&mut r.common.xdata, true);
                r.kind.transform(&Mat3::translate(*v));
                repeats.push((e.handle, r.handle));
                r
            })
            .collect();
        b.entities.push(c);
        for r in again {
            b.entities.push(r);
        }
    }
    follow_outlines(&mut b, &src, &copies);
    let all = || copies.iter().chain(repeats.iter().map(|(a, b)| (a, b)));
    refill_hatches(&mut b, &src, all());
    unlink_open_paths(&mut b, &src, all());
    let def_record = Some(record_handle(d, definition).unwrap_or_else(|| {
        let h = d.new_handle();
        let f = std::sync::Arc::make_mut(&mut d.foreign);
        f.targets.insert(h, ("BLOCK_RECORD".to_string(), definition.to_ascii_uppercase()));
        h
    }));
    // The attribute definitions a visibility state showed or hid in the new block (shown or not
    // there): the reference's attribute made from it is hidden with it. Any other keeps its own
    // hidden state (group 60, as read), whatever else changed. Definitions and attributes are
    // paired by tag and by their place among those of that tag, so two definitions sharing a tag
    // each keep their own.
    let shown_in = |blk: &Block| -> HashMap<(String, usize), bool> {
        let mut nth: HashMap<String, usize> = HashMap::new();
        blk.entities
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::AttDef(ad) => Some((nth_key(&mut nth, &ad.tag), e.common.visible)),
                _ => None,
            })
            .collect()
    };
    let was_shown = shown_in(&src);
    let def_shown: HashMap<(String, usize), bool> = shown_in(&b).into_iter().filter(|(key, now)| was_shown.get(key) != Some(now)).collect();
    let old = ins.block.clone();
    d.blocks.insert(name.clone(), std::sync::Arc::new(b));
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    for (i, (old_h, new_h)) in copies.iter().chain(repeats.iter().map(|(a, b)| (a, b))).enumerate() {
        if let Some(mut x) = f.entities.get(old_h).cloned() {
            for t in &mut x.xdata {
                if t.code == 1005 && Handle::parse_hex(&t.value) == Some(*old_h) {
                    t.value = new_h.hex();
                }
            }
            if arrays.contains_key(old_h) && etag_in(&x.xdata).is_some() {
                mark_repeat(&mut x.xdata, i >= copies.len());
            }
            x.xdict = None;
            // Reactors within the block (an associative hatch's outline) follow to the copies;
            // ones outside it are not ours.
            x.reactors = x.reactors.iter().filter_map(|r| copies.get(r).copied()).collect();
            f.entities.insert(*new_h, x);
        }
    }
    if let Some(rec) = def_record {
        let xdata = vec![tag(1001, BTAG), tag(1070, "1"), tag(1005, rec.hex())];
        f.records.insert(("BLOCK_RECORD".into(), name.to_ascii_uppercase()), ForeignExtra { xdata, ..Default::default() });
    }
    // A block-coordinate change of an attribute definition, seen in the drawing (through the
    // block-to-drawing transform), is the change of the reference's attribute.
    let to_world = ins.transform(src.base.xy());
    let to_block = to_world.inverse().unwrap_or(Mat3::IDENTITY);
    // The insertion point's move for a moved base point (the block's objects moved back by it).
    let shift = to_world.apply(rebase) - to_world.apply(Vec2::ZERO);
    d.modify_entity(insert, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.block = name.clone();
            i.insert = i.insert + shift.to3(0.0);
            let mut nth: HashMap<String, usize> = HashMap::new();
            for a in &mut i.attribs {
                if let Some(shown) = def_shown.get(&nth_key(&mut nth, &a.tag)) {
                    a.modes.hidden = !shown;
                }
                if let Some(t) = attrib_moves.get(&a.tag.to_ascii_uppercase()) {
                    let w = to_block.then(*t).then(Mat3::translate(rebase)).then(to_world);
                    carry_text(&mut a.text, &w);
                    a.transform_multiline(&w);
                }
            }
        }
    })
    .map_err(|e| e.to_string())?;
    let was = current(&m, values, direct);
    record_values(d, insert, def_record, &m, &new, (direct, was.as_ref()));
    drop_if_unused(d, &old);
    Ok(())
}

/// Xdata application AutoCAD marks an array's copies with (all but the first).
const ARRAY_TAG: &str = "AcDbBlockArrayActionTag";

/// Mark xdata `x` as an array's copy (`on`) or not: without the mark AutoCAD can't change the
/// reference again ("Invalid input").
fn mark_repeat(x: &mut Vec<RawTag>, on: bool) {
    if let Some(at) = x.iter().position(|t| t.code == 1001 && t.value.eq_ignore_ascii_case(ARRAY_TAG)) {
        let end = x.iter().skip(at + 1).position(|t| t.code == 1001).map_or(x.len(), |n| at + 1 + n);
        x.drain(at..end);
    }
    if on {
        x.push(tag(1001, ARRAY_TAG));
        x.push(tag(1070, "1"));
    }
}

/// Most copies one change's arrays make.
const MAX_ARRAY: usize = 100_000;

/// Keep `offsets` as copy `c`'s array (in place of one an earlier action gave it), within the
/// budget of `MAX_ARRAY` copies in all (`total`, updated). Over it, nothing is kept or cloned.
fn keep_array(arrays: &mut HashMap<Handle, Vec<Vec2>>, total: &mut usize, c: Handle, offsets: &[Vec2]) -> Result<(), String> {
    let next = total.saturating_sub(arrays.get(&c).map_or(0, Vec::len)).saturating_add(offsets.len());
    if next > MAX_ARRAY {
        return Err(format!("The arrays would make more than {MAX_ARRAY} copies."));
    }
    *total = next;
    arrays.insert(c, offsets.to_vec());
    Ok(())
}

/// Where an array action repeats its objects (offsets from the first copy, which isn't listed)
/// for parameter `kind` with points `b` and `e`, as AutoCAD repeats them: along a linear or polar
/// parameter, one copy for each whole `column` in its distance; across an XY parameter, a whole
/// number of `column`s along X by `row`s along Y, toward the end. Fewer than one of either leaves
/// the object alone.
fn array_offsets(kind: &ParameterKind, b: Vec3, e: Vec3, column: f64, row: f64) -> Result<Vec<Vec2>, String> {
    // How many whole steps of `step` fit in `span` (a little short still counts as whole).
    let fits = |span: f64, step: f64| -> Result<usize, String> {
        if !(step > 0.0 && step.is_finite() && span.is_finite()) {
            return Ok(0);
        }
        let n = (span.abs() / step + 1e-9).floor();
        if n > MAX_ARRAY as f64 {
            return Err(format!("The array would make more than {MAX_ARRAY} copies."));
        }
        Ok(n as usize)
    };
    let d = (e - b).xy();
    match kind {
        ParameterKind::Linear { .. } | ParameterKind::Polar { .. } => {
            let n = fits(d.len(), column)?;
            if n < 2 {
                return Ok(Vec::new());
            }
            let u = d * (1.0 / d.len());
            Ok((1..n).map(|k| u * (k as f64 * column)).collect())
        }
        ParameterKind::Xy { .. } => {
            let (cols, rows) = (fits(d.x, column)?, fits(d.y, row)?);
            if cols < 1 || rows < 1 || cols.saturating_mul(rows) < 2 {
                return Ok(Vec::new());
            }
            if cols.saturating_mul(rows) > MAX_ARRAY {
                return Err(format!("The array would make more than {MAX_ARRAY} copies."));
            }
            let (sx, sy) = (if d.x < 0.0 { -column } else { column }, if d.y < 0.0 { -row } else { row });
            Ok((0..rows).flat_map(|j| (0..cols).map(move |i| Vec2::new(i as f64 * sx, j as f64 * sy))).skip(1).collect())
        }
        _ => Ok(Vec::new()),
    }
}

/// The points of a hatch's boundary object that a loop vertex can sit on: a line's ends, a
/// polyline's vertices (in the block's plane).
fn outline_points(e: &Entity) -> Vec<Vec2> {
    (0..outline_len(e)).filter_map(|k| outline_point(e, k)).collect()
}

/// How many points [`outline_points`] gives for `e`.
fn outline_len(e: &Entity) -> usize {
    match &e.kind {
        EntityKind::Line(_) => 2,
        EntityKind::LwPolyline(pl) if e.common.extrusion.x == 0.0 && e.common.extrusion.y == 0.0 => pl.vertices.len(),
        _ => 0,
    }
}

/// Point `k` of [`outline_points`] for `e`, without listing the others.
fn outline_point(e: &Entity, k: usize) -> Option<Vec2> {
    match &e.kind {
        EntityKind::Line(l) => [l.a.xy(), l.b.xy()].get(k).copied(),
        EntityKind::LwPolyline(pl) if e.common.extrusion.x == 0.0 && e.common.extrusion.y == 0.0 => pl.vertices.get(k).map(|v| v.p),
        _ => None,
    }
}

/// The points of a hatch loop's boundary objects, found by place within a rounding of where they
/// are: a hatch's loop vertices come within about 3e-10 of the points they were made from in the
/// library drawings measured, not always exactly on them.
struct OutlinePoints {
    /// A rounding: a billionth of the largest coordinate (at least of 1).
    tol: f64,
    /// The points by grid cell of side `tol`: the object and the point's index.
    cells: HashMap<(i64, i64), Vec<(Vec2, Handle, usize)>>,
}

/// Most boundary points a vertex is matched against: those in its cell of [`OutlinePoints`] and the
/// eight around it. A vertex with more within reach matches none, and its loop keeps what it has:
/// it can't tell which object it sits on, and a file that piles points on one place would make
/// every vertex look at all of them (CWE-400).
const MAX_NEAR_POINTS: usize = 16;

/// Most boundary points looked through for the loops of one stretched block: a file whose loops
/// each list many boundary objects multiplies them; past this the remaining loops keep what they
/// have (CWE-400).
const MAX_FOLLOWED_POINTS: usize = 4_000_000;

impl OutlinePoints {
    fn new(points: Vec<(Vec2, Handle, usize)>) -> Self {
        let largest = points.iter().map(|(p, ..)| p.x.abs().max(p.y.abs())).filter(|m| m.is_finite()).fold(1.0, f64::max);
        let tol = largest * 1e-9;
        let mut cells: HashMap<(i64, i64), Vec<(Vec2, Handle, usize)>> = HashMap::new();
        for (p, h, k) in points {
            if p.is_finite() {
                cells.entry(Self::cell(p, tol)).or_default().push((p, h, k));
            }
        }
        OutlinePoints { tol, cells }
    }

    fn cell(p: Vec2, tol: f64) -> (i64, i64) {
        // Saturating casts: a far point lands in an edge cell, where only points as far are.
        ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64)
    }

    /// The nearest point within the rounding of `p`, if any; none when more than
    /// [`MAX_NEAR_POINTS`] are within reach.
    fn at(&self, p: Vec2) -> Option<(Handle, usize)> {
        if !p.is_finite() {
            return None;
        }
        let (cx, cy) = Self::cell(p, self.tol);
        let near: Vec<&Vec<(Vec2, Handle, usize)>> = (-1..=1)
            .flat_map(|dx| (-1..=1).map(move |dy| (cx.saturating_add(dx), cy.saturating_add(dy))))
            .filter_map(|key| self.cells.get(&key))
            .collect();
        if near.iter().map(|c| c.len()).sum::<usize>() > MAX_NEAR_POINTS {
            return None;
        }
        let mut best: Option<(f64, Handle, usize)> = None;
        for (q, h, k) in near.into_iter().flatten() {
            let d = q.dist(p);
            if d <= self.tol && best.is_none_or(|(bd, ..)| d < bd) {
                best = Some((d, *h, *k));
            }
        }
        best.map(|(_, h, k)| (h, k))
    }
}

/// Associative hatches of block `b` follow their boundary objects: a straight loop whose every
/// vertex is a point of one of its boundary objects (a line's end, a polyline's vertex, within a
/// rounding) in `before`, the block the copies were made from, takes that point's new place (the
/// first boundary object's, where two meet at the vertex). AutoCAD 2024 fills such a hatch again
/// from its stretched boundary. A loop whose boundary didn't move comes back on its boundary's
/// points, within a rounding of where it was. A loop with a curved edge, or with a vertex on no
/// such point, keeps what it has.
fn follow_outlines(b: &mut Block, before: &Block, copies: &HashMap<Handle, Handle>) {
    let mut budget = MAX_FOLLOWED_POINTS;
    for old in before.entities.iter() {
        let EntityKind::Hatch(h) = &old.kind else { continue };
        let Some(nh) = copies.get(&old.handle).copied() else { continue };
        if !h.associative {
            continue;
        }
        let mut loops: Vec<(usize, Vec<Vec2>)> = Vec::new();
        for (i, l) in h.loops.iter().enumerate() {
            if l.sources.is_empty() || l.vertices.iter().any(|v| v.bulge != 0.0) {
                continue;
            }
            let count: usize = l.sources.iter().filter_map(|s| before.entities.get(*s)).map(|e| outline_len(e)).sum();
            let Some(left) = budget.checked_sub(count) else { continue };
            budget = left;
            // Where each point of the loop's boundary objects is: the object and the point's index.
            let at = OutlinePoints::new(
                l.sources
                    .iter()
                    .filter_map(|s| before.entities.get(*s).map(|e| (*s, e)))
                    .flat_map(|(s, e)| outline_points(e).into_iter().enumerate().map(move |(k, p)| (p, s, k)))
                    .collect(),
            );
            let moved: Option<Vec<Vec2>> = l
                .vertices
                .iter()
                .map(|v| {
                    let (s, k) = at.at(v.p)?;
                    let e = copies.get(&s).and_then(|ns| b.entities.get(*ns))?;
                    outline_point(e, k)
                })
                .collect();
            if let Some(m) = moved {
                loops.push((i, m));
            }
        }
        if loops.is_empty() {
            continue;
        }
        b.entities.modify(nh, |e| {
            if let EntityKind::Hatch(hh) = &mut e.kind {
                for (i, m) in loops {
                    if let Some(l) = hh.loops.get_mut(i) {
                        for (v, p) in l.vertices.iter_mut().zip(m) {
                            v.p = p;
                        }
                    }
                }
            }
        });
    }
}

/// Whether `l` and its objects in `b` are `was` and its objects in `before`, moved together.
fn moved_together(b: &Block, before: &Block, l: &HatchOpenLoop, was: &HatchOpenLoop) -> bool {
    l.moves_from(was).iter().any(|m| {
        was.sources.iter().zip(&l.sources).all(|(s, ns)| match (before.entities.get(*s), b.entities.get(*ns)) {
            (Some(x), Some(y)) => x.kind.is_moved(&y.kind, m),
            // Missing from the block already: left as it was read.
            (None, None) => true,
            _ => false,
        })
    })
}

/// End the links of the paths of associative hatches that aren't closed when the change left them
/// and their objects apart: such a path is never filled again from its objects. `copies`: each
/// object of `before` and a copy of it in `b`.
fn unlink_open_paths<'a>(b: &mut Block, before: &Block, copies: impl Iterator<Item = (&'a Handle, &'a Handle)>) {
    for (old, new) in copies {
        let Some(EntityKind::Hatch(was)) = before.entities.get(*old).map(|e| &e.kind) else { continue };
        if !was.associative || was.open_loops.iter().all(|l| l.sources.is_empty()) {
            continue;
        }
        let Some(EntityKind::Hatch(now)) = b.entities.get(*new).map(|e| &e.kind) else { continue };
        let stale = |(l, sl): (&HatchOpenLoop, &HatchOpenLoop)| !l.sources.is_empty() && !moved_together(b, before, l, sl);
        let stale: Vec<bool> = now.open_loops.iter().zip(&was.open_loops).map(stale).collect();
        if !stale.contains(&true) {
            continue;
        }
        b.entities.modify(*new, |e| {
            let EntityKind::Hatch(h) = &mut e.kind else { return };
            for (l, _) in h.open_loops.iter_mut().zip(&stale).filter(|(_, stale)| **stale) {
                l.sources.clear();
            }
            h.associative = h.loops.iter().map(|l| &l.sources).chain(h.open_loops.iter().map(|l| &l.sources)).any(|s| !s.is_empty());
        });
    }
}

/// Associative hatches of block `b` whose loop is one closed polyline of the block take its
/// outline again (it may have been stretched). A loop stored as open that only moved together with
/// its polyline stays open. `copies`: each object of `before` and a copy of it in `b`.
fn refill_hatches<'a>(b: &mut Block, before: &Block, copies: impl Iterator<Item = (&'a Handle, &'a Handle)>) {
    // Each loop gets its own copy of the outline, so many small loops on one big outline multiply it;
    // past this many vertices in all, the remaining loops keep the outline they have.
    const MAX_REFILLED_VERTICES: usize = 4_000_000;
    let mut budget = MAX_REFILLED_VERTICES;
    let outlines: HashMap<Handle, Vec<cadcraft_geom::PolyVertex>> = b
        .entities
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::LwPolyline(pl) if pl.closed => Some((e.handle, pl.vertices.clone())),
            _ => None,
        })
        .collect();
    let hatches: Vec<Handle> = b.entities.iter().filter(|e| matches!(&e.kind, EntityKind::Hatch(h) if h.associative)).map(|e| e.handle).collect();
    let olds: HashMap<Handle, Handle> = copies.map(|(old, new)| (*new, *old)).collect();
    for h in hatches {
        let was = olds.get(&h).and_then(|old| before.entities.get(*old));
        let kept: Vec<bool> = match (b.entities.get(h).map(|e| &e.kind), was.map(|e| &e.kind)) {
            (Some(EntityKind::Hatch(now)), Some(EntityKind::Hatch(was))) => {
                now.loops.iter().zip(&was.loops).map(|(l, sl)| l.open && moved_together(b, before, &l.as_path(), &sl.as_path())).collect()
            }
            _ => Vec::new(),
        };
        b.entities.modify(h, |e| {
            if let EntityKind::Hatch(hh) = &mut e.kind {
                for (i, l) in hh.loops.iter_mut().enumerate() {
                    if kept.get(i) != Some(&true)
                        && let [s] = l.sources.as_slice()
                        && let Some(vs) = outlines.get(s)
                        && let Some(left) = budget.checked_sub(vs.len())
                    {
                        budget = left;
                        l.vertices.clone_from(vs);
                        l.open = false;
                    }
                }
            }
        });
    }
}

/// The value records of the references to the dynamic block whose record is `def_record` (from
/// any one of them, by graph id): AutoCAD's layout of each record, class ids included.
///
/// Each record is copied once at most: a key naming a record an earlier key already took is
/// skipped. Records are copied per key (and copied again per key when a new reference's data is
/// made), so a file listing one large record under many keys would otherwise multiply its size by
/// the key count (CWE-400); AutoCAD gives every key its own record.
fn templates(d: &Drawing, def_record: Handle) -> HashMap<String, Vec<RawTag>> {
    let objects: HashMap<Handle, &ForeignObject> = d.foreign.objects.iter().map(|o| (o.handle, o)).collect();
    // Dictionary entries looked up through the index, not by scanning every object per
    // dictionary (which is quadratic in the object count).
    let entry = |dict: Handle, key: &str| objects.get(&dict).and_then(|o| dictionary_entry(o, key));
    let mut out: HashMap<String, Vec<RawTag>> = HashMap::new();
    let mut taken: HashSet<Handle> = HashSet::new();
    for rep in d.foreign.objects.iter().filter(|o| o.kind.eq_ignore_ascii_case("DICTIONARY")) {
        // A representation dictionary whose data names this dynamic block.
        let Some(rd) = dictionary_entry(rep, "AcDbRepData").and_then(|h| objects.get(&h)) else { continue };
        if !rd.tags.iter().any(|t| t.code == 340 && Handle::parse_hex(&t.value) == Some(def_record)) {
            continue;
        }
        let Some(values) = dictionary_entry(rep, "AppDataCache").and_then(|c| entry(c, "ACAD_ENHANCEDBLOCKDATA")) else { continue };
        let Some(values) = objects.get(&values) else { continue };
        for (k, h) in dictionary_entries(values) {
            if out.contains_key(&k) || taken.contains(&h) {
                continue;
            }
            if let Some(x) = objects.get(&h).filter(|x| x.kind.eq_ignore_ascii_case("XRECORD")) {
                taken.insert(h);
                out.insert(k, x.tags.clone());
            }
        }
    }
    out
}

/// A dictionary object `h` owned by `owner` with `entries`.
fn dictionary(h: Handle, owner: Handle, entries: &[(&str, Handle)]) -> ForeignObject {
    let mut tags = vec![tag(5, h.hex()), tag(330, owner.hex()), tag(100, "AcDbDictionary"), tag(280, "1"), tag(281, "1")];
    for (k, v) in entries {
        tags.push(tag(3, *k));
        tags.push(tag(360, v.hex()));
    }
    ForeignObject { handle: h, kind: "DICTIONARY".into(), tags }
}

/// `tags` (a template's groups) as new record `h` owned by `owner`: the template's handle, owner
/// and reactors are not ours (inside reactor brackets, 102, everything goes).
fn own(mut tags: Vec<RawTag>, h: Handle, owner: Handle) -> Vec<RawTag> {
    let mut inside = false;
    tags.retain(|t| {
        if t.code == 102 {
            inside = t.value.starts_with('{');
            return false;
        }
        !(inside || t.code == 5 || t.code == 330)
    });
    let at = tags.iter().position(|t| t.code == 100).unwrap_or(0);
    tags.insert(at, tag(330, owner.hex()));
    tags.insert(0, tag(5, h.hex()));
    tags
}

/// Record values `set` (by parameter graph id) in `insert`'s representation data, and the direct
/// change (of parameter `direct`, from value `old`) in its history, creating them when the reference has none. A
/// new reference's data gets a record for everything other references of the dynamic block have
/// (AutoCAD keeps one for each parameter and stretch action), with its own values; with no other
/// reference to copy, a changed value gets a minimal record.
fn record_values(
    d: &mut Drawing,
    insert: Handle,
    def_record: Option<Handle>,
    m: &DynamicBlock,
    set: &BTreeMap<i32, Val>,
    (direct, old): (i32, Option<&Val>),
) {
    let xdict = d.foreign.entities.get(&insert).and_then(|x| x.xdict);
    let rep = xdict.and_then(|x| entry(d, x, "AcDbBlockRepresentation"));
    let cache = rep.and_then(|r| entry(d, r, "AppDataCache"));
    let data = cache.and_then(|c| entry(d, c, "ACAD_ENHANCEDBLOCKDATA"));
    let templates = def_record.map(|r| templates(d, r)).unwrap_or_default();
    let param = |node: i32| m.parameters.iter().find(|p| p.node == node).map(|p| &p.kind);
    let at = |node: i32| match param(node) {
        Some(
            ParameterKind::Visibility { at, .. }
            | ParameterKind::Lookup { at, .. }
            | ParameterKind::Point { at, .. }
            | ParameterKind::BasePoint { at },
        ) => *at,
        _ => Vec3::ZERO,
    };
    let mut objects: Vec<ForeignObject> = Vec::new();
    let mut fresh: Vec<(String, Vec<RawTag>)> = Vec::new();
    let (cache, data) = match (cache, data) {
        (Some(c), Some(h)) => (c, h),
        _ => {
            // Create the representation: reference xdict ▸ AcDbBlockRepresentation ▸ AcDbRepData
            // (the dynamic block's record) and AppDataCache ▸ ACAD_ENHANCEDBLOCKDATA.
            let Some(rec) = def_record else { return };
            let xd = xdict.unwrap_or_else(|| d.new_handle());
            let (rep, rd, cache, data) = (d.new_handle(), d.new_handle(), d.new_handle(), d.new_handle());
            objects.push(dictionary(rep, xd, &[("AcDbRepData", rd), ("AppDataCache", cache)]));
            objects.push(ForeignObject {
                handle: rd,
                kind: "ACDB_BLOCKREPRESENTATION_DATA".into(),
                tags: vec![tag(5, rd.hex()), tag(330, rep.hex()), tag(100, "AcDbBlockRepresentationData"), tag(70, "1"), tag(340, rec.hex())],
            });
            objects.push(dictionary(cache, rep, &[("ACAD_ENHANCEDBLOCKDATA", data)]));
            objects.push(dictionary(data, cache, &[]));
            // Every record the other references have, with this reference's values: its
            // parameters' positions and defaults (lookups as Properties shows them); action
            // records as they are.
            let lookups: HashMap<String, String> = super::custom_properties(d, insert)
                .map(|(_, ps)| ps.into_iter().map(|p| (p.name.to_ascii_uppercase(), p.value)).collect())
                .unwrap_or_default();
            let mut keys: Vec<&String> = templates.keys().collect();
            keys.sort();
            for k in keys {
                let (Ok(node), Some(t)) = (k.parse::<i32>(), templates.get(k)) else { continue };
                let mut tags = t.clone();
                match param(node) {
                    Some(ParameterKind::Visibility { .. } | ParameterKind::Point { .. } | ParameterKind::BasePoint { .. }) => {
                        write_value(&mut tags, &Val::Point(at(node)));
                    }
                    Some(ParameterKind::Lookup { label, .. }) => {
                        write_value(&mut tags, &Val::Point(at(node)));
                        if let Some(v) = lookups.get(&label.to_ascii_uppercase()) {
                            write_value(&mut tags, &Val::Text(v.clone()));
                        }
                    }
                    _ => {}
                }
                if let Some(v) = current(m, &BTreeMap::new(), node) {
                    write_value(&mut tags, &v);
                }
                fresh.push((k.clone(), tags));
            }
            let f = std::sync::Arc::make_mut(&mut d.foreign);
            match f.objects.iter_mut().find(|o| Some(o.handle) == xdict) {
                Some(x) => {
                    x.tags.push(tag(3, "AcDbBlockRepresentation"));
                    x.tags.push(tag(360, rep.hex()));
                }
                None => {
                    objects.push(dictionary(xd, insert, &[("AcDbBlockRepresentation", rep)]));
                    f.entities.entry(insert).or_default().xdict = Some(xd);
                }
            }
            (cache, data)
        }
    };
    let existing: HashMap<String, Handle> = match objects.iter().find(|o| o.handle == data) {
        Some(_) => HashMap::new(),
        None => entries(d, data).into_iter().collect(),
    };
    let mut add: Vec<(String, Handle)> = Vec::new();
    for (key, mut tags) in fresh {
        if let Some(v) = key.parse::<i32>().ok().and_then(|n| set.get(&n)) {
            write_value(&mut tags, v);
        }
        let h = d.new_handle();
        objects.push(ForeignObject { handle: h, kind: "XRECORD".into(), tags: own(tags, h, data) });
        add.push((key, h));
    }
    for (node, v) in set {
        let key = node.to_string();
        if add.iter().any(|(k, _)| *k == key) {
            continue;
        }
        match existing.get(&key) {
            Some(h) => {
                let f = std::sync::Arc::make_mut(&mut d.foreign);
                if let Some(x) = f.objects.iter_mut().find(|o| o.handle == *h) {
                    write_value(&mut x.tags, v);
                }
            }
            None => {
                let h = d.new_handle();
                let mut tags = templates.get(&key).cloned().unwrap_or_else(|| match v {
                    // A flip grip's record: its header's groups and two states, the last one its own.
                    Val::State(_) => vec![tag(100, "AcDbXrecord"), tag(280, "1"), tag(70, "25"), tag(70, "104"), tag(70, "0"), tag(70, "0")],
                    _ => {
                        let p = at(*node);
                        vec![tag(100, "AcDbXrecord"), tag(280, "1"), tag(10, p.x.to_string()), tag(20, p.y.to_string()), tag(30, p.z.to_string())]
                    }
                });
                write_value(&mut tags, v);
                objects.push(ForeignObject { handle: h, kind: "XRECORD".into(), tags: own(tags, h, data) });
                add.push((key, h));
            }
        }
    }
    // The history: AutoCAD replays it over the dynamic block (when the block is redefined), so
    // it must say what was done to this reference.
    let history = entry(d, cache, "ACAD_ENHANCEDBLOCKHISTORY").filter(|h| d.foreign.objects.iter().any(|o| o.handle == *h));
    let mut new_history = None;
    if let (Some(v), Some(p)) = (set.get(&direct), m.parameters.iter().find(|p| p.node == direct)) {
        match history {
            Some(h) => {
                let f = std::sync::Arc::make_mut(&mut d.foreign);
                if let Some(x) = f.objects.iter_mut().find(|o| o.handle == h) {
                    write_history(&mut x.tags, p, old, v);
                }
            }
            None => {
                let h = d.new_handle();
                let mut tags = vec![tag(5, h.hex()), tag(330, cache.hex()), tag(100, "AcDbXrecord"), tag(280, "1"), tag(1070, "3")];
                write_history(&mut tags, p, old, v);
                objects.push(ForeignObject { handle: h, kind: "XRECORD".into(), tags });
                new_history = Some(h);
            }
        }
    }
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    f.objects.extend(objects);
    if let Some(x) = f.objects.iter_mut().find(|o| o.handle == data) {
        for (k, h) in add {
            x.tags.push(tag(3, k));
            x.tags.push(tag(360, h.hex()));
        }
    }
    if let (Some(h), Some(x)) = (new_history, f.objects.iter_mut().find(|o| o.handle == cache)) {
        x.tags.push(tag(3, "ACAD_ENHANCEDBLOCKHISTORY"));
        x.tags.push(tag(360, h.hex()));
    }
}

/// Record the direct change of parameter `p` to `v` in a reference's history (groups `tags`):
/// after its header (`280 1`, `1070 3`), an entry per change: `1071` the id, `300` what, then
/// the value. A visibility state or lookup value goes by the property's name (`1` the text), as
/// does a distance (`40`, in block units: typed in Properties, it replaces its grips' drags); a
/// position as the drag of its grip, `GRIPLOC` with how far it is from where the dynamic block
/// has it (`11/21/31`), when the change moves it (from `old`). An entry for the same id is
/// replaced; a grip back in its place has none.
fn write_history(tags: &mut Vec<RawTag>, p: &super::Parameter, old: Option<&Val>, v: &Val) {
    let grip = |id: i32, moved: Vec3| {
        let home = moved.x.abs() < 1e-9 && moved.y.abs() < 1e-9 && moved.z.abs() < 1e-9;
        let e = vec![
            tag(1071, id.to_string()),
            tag(300, "GRIPLOC"),
            tag(11, moved.x.to_string()),
            tag(21, moved.y.to_string()),
            tag(31, moved.z.to_string()),
        ];
        (id, if home { Vec::new() } else { e })
    };
    // Each grip with where it was, where it is and where the dynamic block has it.
    let grips = |places: &[(Vec3, Vec3, Vec3)]| -> Vec<(i32, Vec<RawTag>)> {
        p.grips
            .iter()
            .zip(places)
            .filter(|(g, (was, is, _))| **g != 0 && (*was - *is).len() > 1e-9)
            .map(|(g, (_, is, home))| grip(*g, *is - *home))
            .collect()
    };
    let was = match old {
        Some(Val::Point(q)) => Some(*q),
        _ => None,
    };
    let changes: Vec<(i32, Vec<RawTag>)> = match (&p.kind, v) {
        (ParameterKind::Visibility { label, .. } | ParameterKind::Lookup { label, .. }, Val::Text(t)) => {
            vec![(p.node, vec![tag(1071, p.node.to_string()), tag(300, label.clone()), tag(1, t.clone())])]
        }
        (ParameterKind::Rotation { label, base: hb, end: he, .. }, Val::Points(b, e)) => {
            let a = rotation_angle(*b, *e, (*hb, *he));
            vec![(p.node, vec![tag(1071, p.node.to_string()), tag(300, label.clone()), tag(40, a.to_string())])]
        }
        (ParameterKind::Flip { label, .. }, Val::Flip(_, _, f)) => {
            vec![(p.node, vec![tag(1071, p.node.to_string()), tag(300, label.clone()), tag(70, i32::from(*f).to_string())])]
        }
        (ParameterKind::Linear { label, .. }, Val::Points(b, e)) => {
            let mut c: Vec<(i32, Vec<RawTag>)> = p.grips.iter().filter(|g| **g != 0).map(|g| (*g, Vec::new())).collect();
            c.push((p.node, vec![tag(1071, p.node.to_string()), tag(300, label.clone()), tag(40, (*e - *b).len().to_string())]));
            c
        }
        (ParameterKind::Point { at, .. }, Val::Point(q)) => grips(&[(was.unwrap_or(*at), *q, *at)]),
        // As drags of the base and end grips from where the dynamic block has them: the entries
        // of all its grips (an XY parameter's corners too) give way to these two.
        (ParameterKind::Polar { base: hb, end: he, .. } | ParameterKind::Xy { base: hb, end: he, .. }, Val::Points(b, e)) => p
            .grips
            .iter()
            .enumerate()
            .filter(|(_, g)| **g != 0)
            .map(|(i, g)| match i {
                0 => grip(*g, *b - *hb),
                1 => grip(*g, *e - *he),
                _ => (*g, Vec::new()),
            })
            .collect(),
        _ => return,
    };
    // The header, then the entries (each from its 1071).
    let start = tags.iter().position(|t| t.code == 1071).unwrap_or(tags.len());
    let mut entries: Vec<Vec<RawTag>> = Vec::new();
    for t in tags.drain(start..) {
        if t.code == 1071 || entries.is_empty() {
            entries.push(Vec::new());
        }
        if let Some(e) = entries.last_mut() {
            e.push(t);
        }
    }
    let id = |e: &[RawTag]| e.first().filter(|t| t.code == 1071).and_then(|t| t.value.trim().parse::<i32>().ok());
    entries.retain(|e| !changes.iter().any(|(c, _)| id(e) == Some(*c)));
    entries.extend(changes.into_iter().map(|(_, e)| e).filter(|e| !e.is_empty()));
    tags.extend(entries.into_iter().flatten());
}

/// Write value `v` into a value record's groups: its text (group 1), or its points in order over
/// the record's points (10/20/30), adding them when it has fewer.
fn write_value(tags: &mut Vec<RawTag>, v: &Val) {
    let points: Vec<Vec3> = match v {
        Val::Text(t) => {
            match tags.iter_mut().find(|x| x.code == 1) {
                Some(x) => x.value.clone_from(t),
                None => tags.push(tag(1, t.clone())),
            }
            return;
        }
        Val::Point(p) => vec![*p],
        Val::At(p, t) => {
            write_value(tags, &Val::Text(t.clone()));
            vec![*p]
        }
        Val::Points(b, e) | Val::Flip(b, e, _) => vec![*b, *e],
        Val::State(f) => {
            set_state(tags, *f);
            return;
        }
    };
    for (i, p) in points.iter().enumerate() {
        // The i-th point's groups, else new ones before any text or a state after the points.
        let find = |tags: &[RawTag], code: i32, n: usize| tags.iter().enumerate().filter(|(_, t)| t.code == code).nth(n).map(|(j, _)| j);
        match (find(tags, 10, i), find(tags, 20, i)) {
            (Some(jx), Some(jy)) => {
                if let Some(t) = tags.get_mut(jx) {
                    t.value = p.x.to_string();
                }
                if let Some(t) = tags.get_mut(jy) {
                    t.value = p.y.to_string();
                }
                if let Some(t) = find(tags, 30, i).and_then(|jz| tags.get_mut(jz)) {
                    t.value = p.z.to_string();
                }
            }
            _ => {
                let first = tags.iter().position(|t| t.code == 10);
                let at =
                    tags.iter().enumerate().position(|(j, t)| t.code == 1 || (t.code == 70 && first.is_some_and(|f| j > f))).unwrap_or(tags.len());
                tags.splice(at..at, [tag(10, p.x.to_string()), tag(20, p.y.to_string()), tag(30, p.z.to_string())]);
            }
        }
    }
    // A flip value's state follows both its points.
    if let Val::Flip(_, _, f) = v {
        set_state(tags, *f);
    }
}

/// Set a record's state: a flip value's group 70 after its points, a flip grip's last group 70
/// after the header's two (`70 25`, `70 104`); added at the end when the record has none.
fn set_state(tags: &mut Vec<RawTag>, on: bool) {
    let first_point = tags.iter().position(|t| t.code == 10);
    let at: Vec<usize> = tags.iter().enumerate().filter(|(_, t)| t.code == 70).map(|(i, _)| i).collect();
    let last = match first_point {
        Some(p) => at.iter().rev().find(|i| **i > p),
        None => at.get(2..).and_then(|rest| rest.last()),
    };
    match last {
        Some(&i) => {
            if let Some(t) = tags.get_mut(i) {
                t.value = i32::from(on).to_string();
            }
        }
        None => tags.push(tag(70, i32::from(on).to_string())),
    }
}

/// The dynamic block's objects whose copies reference values `values` mirror: those held by an
/// odd number of flip actions whose parameter is flipped. A selection that repeats an object
/// mirrors it once, as [`ActionRun::transform`] does, and a reflection line of no length mirrors
/// nothing, as [`transform_of`] makes no mirror across it.
fn flipped_objects(m: &DynamicBlock, values: &BTreeMap<i32, Value>) -> HashSet<Handle> {
    let mut out: HashSet<Handle> = HashSet::new();
    for a in m.actions.iter().filter(|a| matches!(a.kind, ActionKind::Flip)) {
        let Some(Val::Flip(b, e, true)) = a.connections.first().and_then(|(n, _)| current(m, values, *n)) else { continue };
        if (e - b).len() > 1e-12 {
            for h in a.selection.iter().collect::<HashSet<_>>() {
                if !out.remove(h) {
                    out.insert(*h);
                }
            }
        }
    }
    out
}

/// The transform action `a` makes with the changes `set`, if it is one and they change it: a
/// rotate action turns about its base point by the change of its rotation parameter's angle; a flip
/// action mirrors across its flip parameter's reflection line when the state changes; a scale
/// action scales about its base point by how much its distances grew.
fn transform_of(m: &DynamicBlock, values: &BTreeMap<i32, Value>, set: &BTreeMap<i32, Val>, a: &super::Action) -> Result<Option<Mat3>, String> {
    Ok(match &a.kind {
        ActionKind::Rotate { base } => {
            let Some((node, _)) = a.connections.iter().find(|(_, c)| c.eq_ignore_ascii_case("AngleDelta")) else { return Ok(None) };
            let (Some(Val::Points(nb, ne)), Some(Val::Points(ob, oe))) = (set.get(node), current(m, values, *node)) else { return Ok(None) };
            let turn = (*ne - *nb).xy().angle() - (oe - ob).xy().angle();
            let pivot = if base.dependent { *nb + base.offset } else { base.at };
            (turn.abs() > 1e-12 && turn.is_finite()).then(|| Mat3::rotate_about(pivot.xy(), turn))
        }
        ActionKind::Flip => {
            let Some((node, _)) = a.connections.first() else { return Ok(None) };
            let (Some(Val::Flip(b, e, now)), Some(Val::Flip(_, _, was))) = (set.get(node), current(m, values, *node)) else { return Ok(None) };
            (now != &was && (*e - *b).len() > 1e-12).then(|| Mat3::mirror(b.xy(), e.xy()))
        }
        ActionKind::Scale { base } => scale_of(m, values, set, a, base)?,
        _ => None,
    })
}

/// What polar stretch action `a` does with the changes `set`: the turn about its parameter's base
/// point by the change of its angle, and how far the points in its frame move after it (the end
/// point's move less the turn's, times the multiplier, turned by the angle offset). `None` when its
/// parameter didn't change.
fn polar_stretch(
    m: &DynamicBlock,
    values: &BTreeMap<i32, Value>,
    set: &BTreeMap<i32, Val>,
    a: &super::Action,
    multiplier: f64,
    angle_offset: f64,
) -> Option<(Mat3, Vec2)> {
    let (node, _) = a.connections.iter().find(|(n, _)| set.contains_key(n))?;
    let (Some(Val::Points(nb, ne)), Some(Val::Points(ob, oe))) = (set.get(node), current(m, values, *node)) else { return None };
    let (was, now) = ((oe - ob).xy(), (*ne - *nb).xy());
    // A distance of 0 has no direction: nothing turns.
    let delta = if was.len() > 1e-12 && now.len() > 1e-12 { now.angle() - was.angle() } else { 0.0 };
    let turn = Mat3::rotate_about(ob.xy(), delta);
    let mult = if multiplier == 0.0 { 1.0 } else { multiplier };
    let v = (ne.xy() - turn.apply(oe.xy())).rotate(angle_offset) * mult;
    let still = delta.abs() < 1e-12 && v.len() < 1e-12;
    (delta.is_finite() && v.is_finite() && !still).then_some((turn, v))
}

/// The scale factors one change of a scale action may make: past them the objects would vanish
/// or their sizes overflow.
const MIN_SCALE: f64 = 1e-9;
const MAX_SCALE: f64 = 1e9;

/// A scale action's transform for the changes `set`: it scales uniformly by the ratio of the new
/// distance from its parameter's base to its end to the old one (an XY parameter's diagonal, as
/// AutoCAD scales by it), about the base point, which follows the parameter's base point when the
/// action says so. (AutoCAD can scale by an XY parameter's X or Y distance alone, but keeps that
/// choice only in DWG data that isn't read.)
fn scale_of(
    m: &DynamicBlock,
    values: &BTreeMap<i32, Value>,
    set: &BTreeMap<i32, Val>,
    a: &super::Action,
    base: &super::ActionBase,
) -> Result<Option<Mat3>, String> {
    let names = ["Scale", "XScale", "YScale"];
    let Some((node, _)) = a.connections.iter().find(|(n, c)| set.contains_key(n) && names.iter().any(|x| c.eq_ignore_ascii_case(x))) else {
        return Ok(None);
    };
    let (Some(Val::Points(nb, ne)), Some(Val::Points(ob, oe))) = (set.get(node), current(m, values, *node)) else { return Ok(None) };
    let (now, was) = ((*ne - *nb).xy().len(), (oe - ob).xy().len());
    if was < 1e-12 {
        // From nothing no ratio is known.
        return Err(format!("{} can't scale objects from a distance of 0.", a.name));
    }
    let s = now / was;
    if (s - 1.0).abs() < 1e-12 {
        return Ok(None);
    }
    if s.is_nan() || s < MIN_SCALE {
        return Err(format!("{} would scale objects to nothing.", a.name));
    }
    if s > MAX_SCALE {
        return Err(format!("{} would scale objects more than {MAX_SCALE} times.", a.name));
    }
    let pivot = match a.connections.first().and_then(|(n, _)| set.get(n).cloned().or_else(|| current(m, values, *n))) {
        Some(Val::Points(b, _)) if base.dependent => b + base.offset,
        _ => base.at,
    };
    Ok(Some(Mat3::scale_about(pivot.xy(), s)))
}

/// One change to a copied object: a move (of the listed vertices, else all of it) or a turn or
/// mirror.
enum Op {
    Move(Option<Vec<i32>>, Vec2),
    Transform(Mat3),
}

/// Remove anonymous block `name` when nothing refers to it any more (the block a changed
/// reference used to show), with the data kept for its record.
fn drop_if_unused(d: &mut Drawing, name: &str) {
    if !name.starts_with('*') {
        return;
    }
    let refers = |e: &Entity| matches!(&e.kind, EntityKind::Insert(i) if i.block.eq_ignore_ascii_case(name));
    let used = d.model.iter().any(|e| refers(e))
        || d.layouts.iter().any(|l| l.entities.iter().any(|e| refers(e)))
        || d.blocks.values().any(|b| b.entities.iter().any(|e| refers(e)));
    if used {
        return;
    }
    if let Some(b) = d.blocks.remove(name) {
        let f = std::sync::Arc::make_mut(&mut d.foreign);
        f.records.remove(&("BLOCK_RECORD".to_string(), name.to_ascii_uppercase()));
        f.records.remove(&("BLOCK".to_string(), name.to_ascii_uppercase()));
        for e in b.entities.iter() {
            f.entities.remove(&e.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_array_budget_is_taken_before_offsets_are_kept() {
        let mut arrays: HashMap<Handle, Vec<Vec2>> = HashMap::new();
        let mut total = 0;
        let big = vec![Vec2::ZERO; MAX_ARRAY - 10];
        keep_array(&mut arrays, &mut total, Handle(1), &big).unwrap();
        // The next object's array would pass the budget: refused, nothing more kept.
        assert!(keep_array(&mut arrays, &mut total, Handle(2), &[Vec2::ZERO; 20]).is_err());
        assert_eq!((arrays.len(), total), (1, MAX_ARRAY - 10));
        // A copy whose array another action replaces counts once.
        keep_array(&mut arrays, &mut total, Handle(1), &[Vec2::ZERO; 3]).unwrap();
        assert_eq!(total, 3);
        keep_array(&mut arrays, &mut total, Handle(2), &[Vec2::ZERO; 20]).unwrap();
        assert_eq!(total, 23);
    }

    #[test]
    fn a_carried_visibility_grip_moves_with_the_points() {
        let up = |q: Vec3| q + Vec3::new(0.0, 1.0, 0.0);
        let at = Val::At(Vec3::new(2.0, 0.0, 0.0), "Open".into());
        assert_eq!(moved(at, up), Some(Val::At(Vec3::new(2.0, 1.0, 0.0), "Open".into())));
        assert_eq!(moved(Val::Text("Open".into()), up), None);
        assert_eq!(moved(Val::State(true), up), None);
    }

    #[test]
    fn a_polar_stretch_carries_a_visibility_grip() {
        let turn = Mat3::rotate_about(Vec2::ZERO, std::f64::consts::FRAC_PI_2);
        let frame = [Vec2::new(1.0, -1.0), Vec2::new(3.0, 1.0)];
        let at = |x: f64, y: f64| Val::At(Vec3::new(x, y, 0.0), "Open".into());
        let near = |v: Val, x: f64, y: f64| matches!(v, Val::At(p, _) if (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9);
        // In the frame where the dynamic block has it: turned, then moved.
        let v = turned_and_shifted(at(2.0, 0.0), (None, Some(Vec3::new(2.0, 0.0, 0.0))), &frame, (turn, Vec2::new(0.0, 1.0)));
        assert!(near(v, 0.0, 3.0));
        // Outside it: only turned.
        let v = turned_and_shifted(at(5.0, 0.0), (None, Some(Vec3::new(5.0, 0.0, 0.0))), &frame, (turn, Vec2::new(0.0, 1.0)));
        assert!(near(v, 0.0, 5.0));
    }

    fn tagged(h: u64, tag_value: Option<&str>) -> Entity {
        let mut e = Entity::new(Handle(h), EntityKind::Line(crate::Line { a: Vec3::ZERO, b: Vec3::ZERO }));
        if let Some(v) = tag_value {
            e.common.xdata = vec![tag(1001, ETAG), tag(1071, v)];
        }
        e
    }

    #[test]
    fn element_tags_are_read_from_the_entitys_own_xdata() {
        let d = Drawing::new_imperial();
        let mut def = Block::new("DEF");
        def.entities.push(tagged(1, Some("10")));
        def.entities.push(tagged(2, Some("20")));
        let mut anon = Block::new("*U1");
        // Reordered, and the first object left out.
        anon.entities.push(tagged(5, Some("20")));
        anon.entities.push(tagged(6, None));
        assert_eq!(by_tag(&d, &def), vec![(10, Handle(1)), (20, Handle(2))]);
        assert_eq!(by_tag(&d, &anon), vec![(20, Handle(5)), (1_000_001, Handle(6))]);
    }

    #[test]
    fn a_flip_value_s_state_follows_both_its_points() {
        // A one-point record, with and without its state: the end point goes in before the state.
        let one = || vec![tag(10, "0"), tag(20, "0"), tag(30, "0")];
        let flip = Val::Flip(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), true);
        for mut tags in [one(), [one(), vec![tag(70, "0")]].concat()] {
            write_value(&mut tags, &flip);
            let codes: Vec<i32> = tags.iter().map(|t| t.code).collect();
            assert_eq!(codes, [10, 20, 30, 10, 20, 30, 70]);
            assert_eq!(tags.last().map(|t| t.value.as_str()), Some("1"));
        }
    }

    #[test]
    fn a_value_record_listed_under_many_keys_is_copied_once() {
        // One large XRECORD named by many keys of a reference's value dictionary: the templates
        // keep one copy, not one per key.
        let mut d = Drawing::new_imperial();
        let (def_record, rep, rd, cache, values, record) = (Handle(0x10), Handle(0x20), Handle(0x21), Handle(0x22), Handle(0x23), Handle(0x24));
        let keys: Vec<String> = (0..1000).map(|i| i.to_string()).collect();
        let entries: Vec<(&str, Handle)> = keys.iter().map(|k| (k.as_str(), record)).collect();
        let f = std::sync::Arc::make_mut(&mut d.foreign);
        f.objects.push(dictionary(rep, Handle(1), &[("AcDbRepData", rd), ("AppDataCache", cache)]));
        f.objects.push(ForeignObject { handle: rd, kind: "ACDB_BLOCKREPRESENTATION_DATA".into(), tags: vec![tag(340, def_record.hex())] });
        f.objects.push(dictionary(cache, rep, &[("ACAD_ENHANCEDBLOCKDATA", values)]));
        f.objects.push(dictionary(values, cache, &entries));
        f.objects.push(ForeignObject { handle: record, kind: "XRECORD".into(), tags: (0..1000).map(|_| tag(1, "x")).collect() });
        let t = templates(&d, def_record);
        assert_eq!(t.len(), 1, "one record, one template");
        assert_eq!(t.get("0").map(Vec::len), Some(1000));
    }
}
