//! What happens once a drawing file picked in a dialog (Insert ▸ Drawing File..., Insert ▸ DWG
//! Reference...) is placed: the view goes to it when it does not show it, and the user is told
//! that it is there, or why nothing shows. A file's units, its survey coordinates or a mark left
//! far from everything else put it out of sight or make it a speck, and the command then ended as
//! if it had done nothing.

use cadcraft_engine::doc::{Block, BlockBoundsCache, Drawing, EntityKind, Insert, entity_bounds_cached, extent_bounds_cached};
use cadcraft_engine::geom::{Bounds2, Vec2};

use crate::CadApp;

/// An object counts with the others up to this many times the size of the part most of them make.
const NEAR: f64 = 20.0;

/// The placement being watched: INSERT or XATTACH asks for it.
#[derive(Clone, Debug)]
pub struct Placing {
    /// The drawing it goes into (`DocState::uid`).
    uid: u64,
    /// The command's number in the session's count of commands.
    started: u64,
    /// The block placed.
    block: String,
}

/// Watch the command running now, which places `block`.
pub(crate) fn watch(app: &mut CadApp, block: &str) {
    let Some(uid) = app.session.state().ok().map(|st| st.uid) else { return };
    app.canvas.placing = Some(Placing { uid, started: app.session.commands_started, block: block.to_string() });
}

/// Look at the placement once its command has ended. True when there was one to report.
pub(crate) fn tick(app: &mut CadApp) -> bool {
    let Some(p) = &app.canvas.placing else { return false };
    let same_drawing = app.session.state().is_ok_and(|st| st.uid == p.uid);
    // Asking still. A transparent 'ZOOM inside it does not count as another command.
    if same_drawing && app.session.commands_started == p.started && app.session.prompting() {
        return false;
    }
    let Some(p) = app.canvas.placing.take() else { return false };
    // Cancelled, or the user has moved on.
    if !same_drawing || app.session.commands_started != p.started || app.session.last_finished != Some((p.started, true)) {
        return false;
    }
    let Some(seen) = look(app, &p.block) else { return false };
    let message = match seen {
        Seen::Nothing => crate::tf!("{name} is inserted, but there are no objects in its model space to show.", name = p.block.as_str()),
        Seen::Hidden => {
            crate::tf!("{name} is inserted, but its layers are off or frozen, so nothing shows.", name = p.block.as_str())
        }
        Seen::At(b) if app.session.bring_box_into_view(b).unwrap_or(false) => {
            crate::tf!("{name} is inserted. The view did not show it, so it was zoomed to it.", name = p.block.as_str())
        }
        Seen::At(_) => crate::tf!("{name} is inserted.", name = p.block.as_str()),
    }
    .to_string();
    app.session.echo(message.clone());
    app.set_status(message);
    true
}

enum Seen {
    Nothing,
    Hidden,
    At(Bounds2),
}

/// What there is to see of the newest reference to `name` in the space being edited: the last one,
/// as objects are added at the end (a file's own handles can be higher than new ones).
fn look(app: &CadApp, name: &str) -> Option<Seen> {
    let d = app.session.doc().ok()?;
    let is_it = |k: &EntityKind| matches!(k, EntityKind::Insert(i) if i.block.eq_ignore_ascii_case(name));
    let e = d.space(&app.session.space())?.iter().filter(|e| is_it(&e.kind)).last()?;
    let EntityKind::Insert(insert) = &e.kind else { return None };
    let block = d.block(name)?;
    if block.entities.iter().next().is_none() {
        return Some(Seen::Nothing);
    }
    if !d.in_extents(e) {
        return Some(Seen::Hidden);
    }
    // On a layer turned off, the reference hides only what takes its layer.
    let b = main_bounds(d, block, d.is_visible(e));
    Some(if b.is_empty() { Seen::Hidden } else { Seen::At(placed_bounds(insert, block, b)) })
}

/// Where `insert` puts the box `b` of its block's objects.
fn placed_bounds(insert: &Insert, block: &Block, b: Bounds2) -> Bounds2 {
    let m = insert.transform(block.base.xy());
    Bounds2::from_points(b.corners().map(|p| m.apply(p)))
}

/// The box of the objects of `block` that show, without the few that lie far away from the rest: a
/// survey drawing often has a mark left at the origin, millions of units from the map, and the
/// box of both is almost all empty. `on_zero`: whether its objects on layer 0 show, as they take the
/// layer of the reference.
pub(crate) fn main_bounds(d: &Drawing, block: &Block, on_zero: bool) -> Bounds2 {
    let mut cache = BlockBoundsCache::default();
    let boxes: Vec<Bounds2> = block
        .entities
        .iter()
        .filter(|e| match &e.kind {
            _ if e.common.layer == "0" => on_zero && e.common.visible && !d.is_hidden_object(e.handle),
            // A reference on a layer turned off still draws its objects on other layers.
            EntityKind::Insert(_) => d.in_extents(e),
            _ => d.is_visible(e),
        })
        // What is drawn leaves out nested layers turned off, the extents a clip's hidden frame.
        .map(|e| if extent_bounds_cached(d, e, &mut cache).is_empty() { Bounds2::EMPTY } else { entity_bounds_cached(d, e, 0, &mut cache) })
        .filter(|b| !b.is_empty())
        .collect();
    without_strays(&boxes)
}

/// The box of `boxes` without those far from where most of them are.
fn without_strays(boxes: &[Bounds2]) -> Bounds2 {
    let all = |it: &mut dyn Iterator<Item = &Bounds2>| it.fold(Bounds2::EMPTY, |u, b| u.union(b));
    let size = |b: &Bounds2| b.width().max(b.height());
    let Some(largest) = boxes.iter().max_by(|a, b| size(a).total_cmp(&size(b))) else { return Bounds2::EMPTY };
    let middle = |of: fn(&Bounds2) -> f64| {
        let mut v: Vec<f64> = boxes.iter().map(of).collect();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or_default()
    };
    // Of two objects neither is where most are: the larger is the drawing.
    let center = if boxes.len() < 3 { largest.center() } else { Vec2::new(middle(|b| b.center().x), middle(|b| b.center().y)) };
    let reach = |b: &Bounds2| b.center().dist(center) + size(b) / 2.0;
    let mut reaches: Vec<f64> = boxes.iter().map(reach).collect();
    reaches.sort_by(f64::total_cmp);
    let most = reaches.get((reaches.len() - 1) * 3 / 4).copied().unwrap_or_default();
    // Objects of no size in one place say nothing about how far is far.
    let near = if most > 0.0 { most * NEAR } else { f64::INFINITY };
    all(&mut boxes.iter().filter(|b| reach(b) <= near))
}
