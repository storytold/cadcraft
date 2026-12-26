//! Which blocks a plot draws, by the rules the renderer draws with.

use std::collections::{HashSet, VecDeque};

use cadcraft_doc::{Block, Drawing, Entity, EntityKind, EntityStore, Handle, MAX_BLOCK_DEPTH, Space};
use cadcraft_geom::Mat3;

use super::Ctx;
use super::blocks::sub_ctx;
use super::draw::drawn;
use super::loops::drawn_blocks;
use super::pipeline::{main_viewport_frozen, top_ctx};
use super::props::resolve;
use super::viewports::{MAX_VIEWPORTS, viewport_shown, views_model};

/// The blocks a plot of `space` draws, directly or through other blocks, the model space seen
/// through a layout's viewports included; a block can be listed more than once. A reference on a
/// layer that is off or not plotted counts: what its block has on other layers is still drawn. Where
/// a viewport looks or a reference is clipped doesn't matter, so a block without objects (a missing
/// xref, whose extents aren't known) counts wherever it is.
pub fn plotted_blocks<'d>(d: &'d Drawing, space: &Space) -> Vec<&'d Block> {
    let mut out = Vec::new();
    let Some(store) = d.space(space) else { return out };
    if matches!(space, Space::Model) {
        collect(d, store, &[], &mut out);
        return out;
    }
    collect(d, store, &main_viewport_frozen(store), &mut out);
    let viewports = store.iter().filter_map(|e| if let EntityKind::Viewport(vp) = &e.kind { Some((e, vp)) } else { None });
    for (e, vp) in viewports.take(MAX_VIEWPORTS) {
        if viewport_shown(d, e, vp) && vp.on && views_model(vp) {
            collect(d, &d.model, &vp.frozen_layers, &mut out);
        }
    }
    out
}

/// Add to `out` the blocks the objects of `store` draw where the layers `frozen` are frozen.
fn collect<'d>(d: &'d Drawing, store: &EntityStore, frozen: &[String], out: &mut Vec<&'d Block>) {
    let mut walk = Walk { d, seen: HashSet::new(), queue: VecDeque::new() };
    let top = top_ctx(d, Mat3::IDENTITY, Handle(0), frozen, &[]);
    for e in store.iter() {
        walk.enter(&top, e);
    }
    while let Some((ctx, block)) = walk.queue.pop_front() {
        out.push(block);
        for e in block.entities.iter() {
            walk.enter(&ctx, e);
        }
    }
}

/// A walk through the blocks drawn, level by level: a block is first met at its shallowest, so the
/// nesting limit leaves out only what no path reaches within it.
struct Walk<'a, 'd> {
    d: &'d Drawing,
    /// The blocks met, each with the layer its objects on layer 0 take. Each pair is walked once,
    /// so the walk ends, cycles included.
    seen: HashSet<(*const Block, Option<String>)>,
    queue: VecDeque<(Ctx<'a>, &'d Block)>,
}

impl<'a> Walk<'a, '_> {
    /// Queue the blocks that `e`, met in `ctx`, draws when plotted.
    fn enter(&mut self, ctx: &Ctx<'a>, e: &Entity) {
        if ctx.depth >= MAX_BLOCK_DEPTH || self.d.is_hidden_object(e.handle) {
            return;
        }
        let (mut blocks, mut objects) = (Vec::new(), usize::MAX);
        drawn_blocks(self.d, e, &mut blocks, &mut objects);
        if blocks.is_empty() || drawn(ctx, e, resolve(ctx, e, true).4).is_none() {
            return;
        }
        for block in blocks {
            let inner = sub_ctx(ctx, e, Mat3::IDENTITY);
            if self.seen.insert((std::ptr::from_ref(block), inner.block_layer.clone())) {
                self.queue.push_back((inner, block));
            }
        }
    }
}
