use super::{
    Accept, Common, EntityKind, Handle, Input, Interactive, MAX_BLOCK_DEPTH, MAX_GEN, Mat3, Prompt, Result, Session, Step, Value, Vec2, bad, curves,
    json, other, point_param, push_entity, targets,
};
use crate::cmd::modify::{place_at, splits_when_stretched, stretched_pieces};
use crate::snap::plan_z;

// =====================================================================================
// NCOPY
// =====================================================================================

/// Block entities one NCOPY may visit in all, leaves or not: references to shared, empty or
/// repeated sub-blocks multiply the visits (not the leaves) with each level of nesting.
const MAX_VISITS: usize = 1_000_000;

/// A nested object as its block reference draws it: more than one piece where the reference scales
/// it unevenly and its own kind can't hold the result (a polyline with arcs).
type Leaf = Vec<(Common, EntityKind)>;

/// Charge `n` more visits to the allowance; an error when that takes it past [`MAX_VISITS`] (a
/// total of exactly [`MAX_VISITS`] is still allowed).
fn charge(visits: &mut usize, n: usize) -> Result<()> {
    *visits = visits.saturating_add(n);
    if *visits > MAX_VISITS {
        return Err(other("The block reference nests too many objects to copy."));
    }
    Ok(())
}

/// The leaf objects of a block reference in world coordinates (nested references expanded). `z` is
/// the height of the insertion point and the Z scale, as [`plan_z`] gives them; `None` leaves the
/// heights as the block has them. An error when the nesting needs more than [`MAX_VISITS`] visits
/// (each piece of a stretched object counts, charged before the pieces are made). The cap on
/// generated objects is not checked here: it bounds what is copied, not what is looked through.
fn nested_leaves(
    d: &cadcraft_doc::Drawing,
    ins: &cadcraft_doc::Insert,
    m: &Mat3,
    z: Option<(f64, f64)>,
    depth: usize,
    visits: &mut usize,
    out: &mut Vec<Leaf>,
) -> Result<()> {
    if depth >= MAX_BLOCK_DEPTH {
        return Ok(());
    }
    let Some(b) = d.block(&ins.block) else { return Ok(()) };
    let mm = m.then_before(ins.transform(b.base.xy()));
    let stretched = mm.similarity_scale().is_none();
    // The block's own coordinates, where the references nested in it are placed.
    let inside = z.map(|(at, f)| (at - f * b.base.z, f));
    for e in b.entities.iter() {
        charge(visits, 1)?;
        match &e.kind {
            EntityKind::Insert(inner) => {
                let zz = inside.and_then(|outer| plan_z(&e.common, inner, outer));
                nested_leaves(d, inner, &mm, zz, depth + 1, visits, out)?;
            }
            EntityKind::AttDef(_) => {}
            k => {
                // A stretched polyline that splits makes at most one piece per vertex: charge those
                // before making them, so the work is bounded and not paid for and then refused.
                // Any other object is one piece.
                let most = match &e.kind {
                    EntityKind::LwPolyline(p) if stretched && splits_when_stretched(p) => p.vertices.len().max(1),
                    _ => 1,
                };
                charge(visits, most - 1)?;
                let mut pieces = stretched.then(|| stretched_pieces(e, &mm)).flatten().unwrap_or_else(|| {
                    let mut copy = (**e).clone();
                    copy.kind.transform(&mm);
                    vec![copy]
                });
                if let Some(z) = z {
                    pieces.iter_mut().for_each(|copy| place_at(z, b.base.z, k, copy));
                }
                charge(visits, pieces.len().saturating_sub(most))?;
                out.push(pieces.into_iter().map(|copy| (copy.common, copy.kind)).collect());
            }
        }
    }
    Ok(())
}

fn leaves_of(s: &Session, h: Handle, visits: &mut usize) -> Result<Vec<Leaf>> {
    let e = curves::entity(s, h)?;
    let EntityKind::Insert(ins) = &e.kind else { return Err(other("Select a block reference.")) };
    let mut out = Vec::new();
    nested_leaves(s.doc()?, ins, &Mat3::IDENTITY, plan_z(&e.common, ins, (0.0, 1.0)), 0, visits, &mut out)?;
    Ok(out)
}

fn nearest_leaf(leaves: Vec<Leaf>, p: Vec2) -> Option<Leaf> {
    let distance = |leaf: &Leaf| leaf.iter().map(|(_, k)| curves::kind_distance(k, p)).fold(f64::INFINITY, f64::min);
    leaves.into_iter().min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

fn place_copies(s: &mut Session, items: &[(Common, EntityKind)], delta: Vec2) -> Result<Vec<Handle>> {
    let space = s.space();
    let m = Mat3::translate(delta);
    let mut out = Vec::new();
    for (c, k) in items {
        let mut k = k.clone();
        k.transform(&m);
        out.push(push_entity(s, &space, c.clone(), k)?);
    }
    Ok(out)
}

pub(super) fn run_ncopy(s: &mut Session, p: &Value) -> Result<Value> {
    let h = targets(s, p)?.first().copied().ok_or_else(|| bad("ncopy", "`handle` (block reference) is required"))?;
    let leaves = leaves_of(s, h, &mut 0)?;
    let items: Vec<(Common, EntityKind)> = match point_param(p, "pick") {
        Some(q) => nearest_leaf(leaves, q).unwrap_or_default(),
        None => {
            // A whole copy makes every piece of every leaf: refuse it past the cap on generated
            // objects (exactly the cap is allowed) before any is placed.
            if leaves.iter().map(Vec::len).fold(0usize, usize::saturating_add) > MAX_GEN {
                return Err(other("The block reference nests too many objects to copy."));
            }
            leaves.into_iter().flatten().collect()
        }
    };
    if items.is_empty() {
        return Err(other("The block reference has no nested objects."));
    }
    let delta = match (point_param(p, "delta"), point_param(p, "from"), point_param(p, "to")) {
        (Some(d), _, _) => d,
        (None, Some(a), Some(b)) => b - a,
        _ => Vec2::ZERO,
    };
    let hs = place_copies(s, &items, delta)?;
    Ok(json!({ "handles": hs.iter().map(|h| h.hex()).collect::<Vec<_>>() }))
}

#[derive(Default)]
pub(super) struct NcopyM {
    items: Vec<(Common, EntityKind)>,
    selecting_done: bool,
    /// Block entities visited by every selection so far: one allowance for the whole command.
    visits: usize,
    base: Option<Vec2>,
    /// The base point taken as a displacement (Enter at the second point prompt), worked out when
    /// the base point was entered: typed text is a vector, anything else the point itself. Kept
    /// here because a point refused at the second prompt changes what the session remembers.
    base_displacement: Option<Vec2>,
}

impl Interactive for NcopyM {
    fn name(&self) -> &'static str {
        "NCOPY"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        s.set_selection(Vec::new());
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match (self.selecting_done, self.base) {
            (false, _) => Prompt::new("Select nested objects to copy", Accept::POINT).kw(&["Settings"]),
            (true, None) => Prompt::new("Specify base point", Accept::POINT).kw(&["Displacement", "Multiple"]).default("Displacement"),
            (true, Some(b)) => Prompt::new("Specify second point or <use first point as displacement>", Accept::POINT).base(b),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if !self.selecting_done {
            return match i {
                Input::Point(p) => {
                    let h = curves::pick_at(s, p).ok_or_else(|| other("*Invalid selection*"))?;
                    let leaf = nearest_leaf(leaves_of(s, h, &mut self.visits)?, p).ok_or_else(|| other("Nothing nested there."))?;
                    // The whole leaf fits under the cap on objects, or it is refused and the
                    // pieces picked so far stay as they are.
                    if leaf.len() > MAX_GEN.saturating_sub(self.items.len()) {
                        return Err(other("Too many objects to copy."));
                    }
                    if let Some((_, kind)) = leaf.first() {
                        s.echo(format!("Nested object: {}", kind.type_name()));
                    }
                    self.items.extend(leaf);
                    Ok(Step::Continue)
                }
                Input::Keyword(_) => {
                    s.echo("Insert mode: Copy (nested objects are copied as independent objects).");
                    Ok(Step::Continue)
                }
                Input::Enter => {
                    if self.items.is_empty() {
                        return Ok(Step::Cancel);
                    }
                    self.selecting_done = true;
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            };
        }
        match (self.base, i) {
            (None, Input::Point(p)) => {
                self.base = Some(p);
                self.base_displacement = Some(s.first_point_as_displacement(p));
                Ok(Step::Continue)
            }
            (None, Input::Enter | Input::Keyword(_)) => {
                place_copies(s, &self.items, Vec2::ZERO)?;
                Ok(Step::Done)
            }
            (Some(b), Input::Point(p)) => {
                place_copies(s, &self.items, p - b)?;
                Ok(Step::Done)
            }
            (Some(b), Input::Enter) => {
                let d = self.base_displacement.unwrap_or(b);
                place_copies(s, &self.items, d)?;
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<EntityKind> {
        let Some(b) = self.base else { return Vec::new() };
        let m = Mat3::translate(c - b);
        self.items
            .iter()
            .take(500)
            .map(|(_, k)| {
                let mut k = k.clone();
                k.transform(&m);
                k
            })
            .collect()
    }
}
