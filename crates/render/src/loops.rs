//! Loops in the block graph, for dimensions inside blocks (#1923).
//!
//! A block leads to the blocks that drawing its contents draws in turn: those of its block
//! references, dimensions and multileaders, also inside proxy graphics. A dimension inside block
//! `C` whose own block leads back to `C` is part of a loop: drawn from its block, it would draw `C`
//! again, and every such dimension again at each level down to `MAX_BLOCK_DEPTH`. With k of them
//! in the loop that is up to k^16 copies, or one per ordering of the distinct blocks on the loop,
//! which only the expansion budget cuts. Such a dimension is drawn from its definition points
//! instead, as one whose block is missing is. The loops are those of the drawing's data: an
//! object on the way that is hidden or on a layer that is off still closes one.

use std::collections::HashMap;
use std::sync::OnceLock;

use cadcraft_doc::{Block, Drawing, Entity, EntityKind};

/// The most blocks, and objects in them, that the search from a dimension's block looks at before
/// the whole block graph is searched instead: room for a dimension's block and the blocks of its
/// arrowheads, which is what such a search usually meets.
const NEARBY_BLOCKS: usize = 16;
const NEARBY_OBJECTS: usize = 256;

/// The loops of a drawing's block graph, worked out at most once and answering from memory after
/// that. A build shares one of these between its parts; a pick or a bounds query keeps one for its
/// walk, so a dimension on a loop is decided once rather than at every such object.
#[derive(Default)]
pub struct BlockLoops {
    /// The component of each block that shares one with another block, by the block's address.
    component: OnceLock<HashMap<usize, usize>>,
    /// The whole-graph work estimate: `Some` is the count, `None` is a count that passed the
    /// largest allowance any walk can spend. Both answers are remembered, so a refusal is never
    /// counted again.
    work: OnceLock<Option<usize>>,
}

/// The largest number of objects any walk may spend on a whole-block-graph search: the renderer's
/// block expansion cap, which is also the proof walk's visit cap. A count past this is refused for
/// every caller, so one refusal answer is sound for all of them.
const MAX_WHOLE_GRAPH_WORK: usize = crate::MAX_BLOCK_EXPANSION;

// How many whole-graph estimates a thread counted (a work count for the once-per-cache rule, not
// a clock), and the longest graphics list an estimate queued (a test counts it to prove the
// list never grows past the remaining allowance).
#[cfg(test)]
std::thread_local! {
    static ESTIMATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LONGEST_PENDING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The number of whole-graph estimates this thread counted: a test counts these to prove one
/// estimate per query and one refusal per cache.
#[cfg(test)]
pub(crate) fn estimate_count() -> usize {
    ESTIMATES.with(std::cell::Cell::get)
}

/// The longest graphics work list the last estimate queued this thread.
#[cfg(test)]
pub(crate) fn longest_pending_graphics() -> usize {
    LONGEST_PENDING.with(std::cell::Cell::get)
}

#[cfg(test)]
fn note_pending(len: usize) {
    LONGEST_PENDING.with(|c| c.set(c.get().max(len)));
}

impl BlockLoops {
    /// A cache that has not answered yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether block `to` leads back to block `from` in `d`: it is `from`, or drawing `to` draws
    /// `from` again. A short search from `to` answers for ordinary blocks. Past it, the loops of
    /// the whole block graph are found once and remembered.
    pub fn leads_back(&self, d: &Drawing, from: &Block, to: &Block) -> bool {
        if std::ptr::eq(from, to) {
            return true;
        }
        if let Some(component) = self.component.get() {
            return on_one_loop(component, from, to);
        }
        match reaches_nearby(d, to, from) {
            Some(found) => found,
            None => on_one_loop(self.components(d), from, to),
        }
    }

    /// Whether the short search settles that block `to` leads back to block `from` in `d`:
    /// `Some(answer)`, or `None` when it did not settle and the whole block graph must be searched
    /// instead. The short search has its own fixed limits ([`NEARBY_BLOCKS`], [`NEARBY_OBJECTS`]),
    /// as in a build, so a caller does not count it against a work budget: ordinary dimensions
    /// would use up that budget. A caller charges [`BlockLoops::whole_graph_estimate`] before asking
    /// [`BlockLoops::leads_back`] for the rest.
    pub fn nearby(d: &Drawing, from: &Block, to: &Block) -> Option<bool> {
        if std::ptr::eq(from, to) {
            return Some(true);
        }
        reaches_nearby(d, to, from)
    }

    /// The objects a whole-block-graph search looks at in `d`, or `None` once that count passes
    /// [`MAX_WHOLE_GRAPH_WORK`], the largest allowance any walk can spend on the search. The
    /// answer, including a refusal, is measured at most once for the life of this cache: a caller
    /// that shares it between the walks of one query counts the graph once, and a refusal is not
    /// repeated for every object that asks.
    pub fn whole_graph_estimate(&self, d: &Drawing) -> Option<usize> {
        self.whole_graph_estimate_with(d, MAX_WHOLE_GRAPH_WORK)
    }

    /// The objects a whole-block-graph search looks at in `d`, counted no further than `cap`.
    /// The first answer this cache gives stands, whatever allowance asked for it: a refusal at a
    /// larger cap means every caller must refuse too.
    fn whole_graph_estimate_with(&self, d: &Drawing, cap: usize) -> Option<usize> {
        *self.work.get_or_init(|| {
            #[cfg(test)]
            ESTIMATES.with(|c| c.set(c.get().saturating_add(1)));
            whole_graph_work_up_to(d, cap)
        })
    }

    /// Whether the whole block graph has been searched: after that [`BlockLoops::leads_back`]
    /// answers without looking at `d`.
    pub fn initialised(&self) -> bool {
        self.component.get().is_some()
    }

    /// The objects a whole-block-graph search looks at in `d`: charge this before
    /// [`BlockLoops::leads_back`] may run it. The count stops at [`MAX_WHOLE_GRAPH_WORK`], the
    /// most any walk may spend, and a count past it is reported as that limit plus one so a
    /// caller's own allowance refuses it.
    pub fn whole_graph_work(d: &Drawing) -> usize {
        whole_graph_work_up_to(d, MAX_WHOLE_GRAPH_WORK).unwrap_or_else(|| MAX_WHOLE_GRAPH_WORK.saturating_add(1))
    }

    /// The number of each block on a loop, from the strongly connected components of the block
    /// graph, computed once. Blocks that do not share a loop with another block are left out.
    fn components(&self, d: &Drawing) -> &HashMap<usize, usize> {
        self.component.get_or_init(|| {
            let blocks: Vec<&Block> = d.blocks.values().map(|b| &**b).collect();
            let index: HashMap<usize, usize> = blocks.iter().enumerate().map(|(i, b)| (address(b), i)).collect();
            let edges: Vec<Vec<usize>> = blocks
                .iter()
                .map(|b| {
                    let (mut drawn, mut unlimited) = (Vec::new(), usize::MAX);
                    for e in b.entities.iter() {
                        drawn_blocks(d, e, &mut drawn, &mut unlimited);
                    }
                    drawn.into_iter().filter_map(|t| index.get(&address(t)).copied()).collect()
                })
                .collect();
            let mut component = HashMap::new();
            for (n, members) in components(&edges).into_iter().filter(|c| c.len() > 1).enumerate() {
                for i in members {
                    if let Some(b) = blocks.get(i) {
                        component.insert(address(b), n);
                    }
                }
            }
            component
        })
    }
}

/// The objects a whole-block-graph search looks at in `d`, or `None` once the count passes `cap`.
/// Blocks come first, then the entities of every definition and of their proxy graphics, as the
/// search's own walk reads them. Counting stops at `cap`, so a hostile graph cannot make an
/// estimate spend more than the largest allowance a walk could use.
fn whole_graph_work_up_to(d: &Drawing, cap: usize) -> Option<usize> {
    #[cfg(test)]
    note_pending(0);
    let mut work = d.blocks.len();
    if work > cap {
        return None;
    }
    let mut pending: Vec<&Entity> = Vec::new();
    for b in d.blocks.values() {
        for e in b.entities.iter() {
            work = work.saturating_add(1);
            if work > cap {
                return None;
            }
            if let EntityKind::Unknown(u) = &e.kind
                && !queue_graphics(&mut pending, u, &mut work, cap)
            {
                return None;
            }
        }
    }
    while let Some(e) = pending.pop() {
        if let EntityKind::Unknown(u) = &e.kind
            && !queue_graphics(&mut pending, u, &mut work, cap)
        {
            return None;
        }
    }
    Some(work)
}

/// Charge every graphic `u` draws, then queue it. Each entry is charged here, before it can be
/// copied into `pending`, so a hostile graphics list cannot grow the work list past the remaining
/// allowance: the whole list is refused instead. The queued entry is not charged again when it is
/// read.
fn queue_graphics<'a>(pending: &mut Vec<&'a Entity>, u: &'a cadcraft_doc::Unknown, work: &mut usize, cap: usize) -> bool {
    let next = work.saturating_add(u.graphics.len());
    if next > cap {
        return false;
    }
    *work = next;
    #[cfg(test)]
    note_pending(pending.len().saturating_add(u.graphics.len()));
    pending.extend(u.graphics.iter());
    true
}

/// Whether `a` and `b` lie on one loop (so each leads to the other).
fn on_one_loop(component: &HashMap<usize, usize>, a: &Block, b: &Block) -> bool {
    component.get(&address(a)).is_some_and(|c| component.get(&address(b)) == Some(c))
}

/// Whether `start` leads to `target`, when looking at no more than [`NEARBY_BLOCKS`] blocks and
/// [`NEARBY_OBJECTS`] objects in them settles it.
fn reaches_nearby(d: &Drawing, start: &Block, target: &Block) -> Option<bool> {
    let mut found: Vec<&Block> = vec![start];
    let mut objects = NEARBY_OBJECTS;
    let mut drawn = Vec::new();
    let mut next = 0;
    while let Some(b) = found.get(next).copied() {
        next += 1;
        for e in b.entities.iter() {
            if !drawn_blocks(d, e, &mut drawn, &mut objects) {
                return None;
            }
        }
        for t in drawn.drain(..) {
            if std::ptr::eq(t, target) {
                return Some(true);
            }
            if !found.iter().any(|f| std::ptr::eq(*f, t)) {
                if found.len() >= NEARBY_BLOCKS {
                    return None;
                }
                found.push(t);
            }
        }
    }
    Some(false)
}

fn address(b: &Block) -> usize {
    std::ptr::from_ref(b) as usize
}

/// Push each block that `e` draws itself, as the renderer finds it by name, counting the objects
/// looked at (`e` and its proxy graphics) against `objects`: false when they run out.
fn drawn_blocks<'d>(d: &'d Drawing, e: &Entity, drawn: &mut Vec<&'d Block>, objects: &mut usize) -> bool {
    // Proxy graphics wait here (no allocation for other objects).
    let mut pending: Vec<&Entity> = Vec::new();
    let mut next = Some(e);
    while let Some(e) = next.take().or_else(|| pending.pop()) {
        let Some(left) = objects.checked_sub(1) else { return false };
        *objects = left;
        let name = match &e.kind {
            EntityKind::Insert(i) => Some(i.block.as_str()),
            EntityKind::Dimension(dm) => dm.block.as_deref(),
            EntityKind::MLeader(m) => m.block.as_ref().map(|i| i.block.as_str()),
            EntityKind::Unknown(u) => {
                pending.extend(u.graphics.iter());
                None
            }
            _ => None,
        };
        if let Some(b) = name.and_then(|n| d.block(n)) {
            drawn.push(&**b);
        }
    }
    true
}

/// The strongly connected components of the graph with `edges[i]` leaving node `i` (Tarjan's
/// algorithm, with an explicit stack so a long chain of blocks can't overflow the call stack).
fn components(edges: &[Vec<usize>]) -> Vec<Vec<usize>> {
    const UNSEEN: usize = usize::MAX;
    let n = edges.len();
    let (mut order, mut low, mut on_stack) = (vec![UNSEEN; n], vec![0; n], vec![false; n]);
    let (mut next, mut stack, mut out) = (0, Vec::new(), Vec::new());
    let mut visit = |v: usize, order: &mut [usize], low: &mut [usize], on_stack: &mut [bool], stack: &mut Vec<usize>| {
        if let (Some(o), Some(l), Some(s)) = (order.get_mut(v), low.get_mut(v), on_stack.get_mut(v)) {
            (*o, *l, *s) = (next, next, true);
            next += 1;
            stack.push(v);
        }
    };
    for root in 0..n {
        if order.get(root) != Some(&UNSEEN) {
            continue;
        }
        visit(root, &mut order, &mut low, &mut on_stack, &mut stack);
        // Nodes being visited, each with the position of its next edge.
        let mut path: Vec<(usize, usize)> = vec![(root, 0)];
        while let Some((v, at)) = path.last_mut() {
            let v = *v;
            if let Some(&w) = edges.get(v).and_then(|es| es.get(*at)) {
                *at += 1;
                match order.get(w).copied() {
                    Some(UNSEEN) => {
                        visit(w, &mut order, &mut low, &mut on_stack, &mut stack);
                        path.push((w, 0));
                    }
                    Some(ow) if on_stack.get(w) == Some(&true) => {
                        if let Some(l) = low.get_mut(v) {
                            *l = (*l).min(ow);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            path.pop();
            let low_v = low.get(v).copied().unwrap_or(0);
            if let Some(l) = path.last().and_then(|(u, _)| low.get_mut(*u)) {
                *l = (*l).min(low_v);
            }
            if order.get(v) == Some(&low_v) {
                let mut members = Vec::new();
                while let Some(w) = stack.pop() {
                    if let Some(s) = on_stack.get_mut(w) {
                        *s = false;
                    }
                    members.push(w);
                    if w == v {
                        break;
                    }
                }
                out.push(members);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::components;
    use super::*;
    use cadcraft_doc::{Handle, Insert};
    use cadcraft_geom::Vec3;

    fn sorted(mut c: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
        c.iter_mut().for_each(|m| m.sort_unstable());
        c.sort();
        c
    }

    #[test]
    fn components_group_exactly_the_nodes_that_reach_each_other() {
        // 0 -> 1 -> 2 -> 0 is a loop; 2 -> 3 -> 4 -> 3 is another, reached from the first; 5
        // reaches 0 but nothing reaches 5; 6 holds only a loop to itself.
        let edges = vec![vec![1], vec![2], vec![0, 3], vec![4], vec![3], vec![0], vec![6]];
        assert_eq!(sorted(components(&edges)), vec![vec![0, 1, 2], vec![3, 4], vec![5], vec![6]]);
        // A long chain closing on its start is one component, without deep recursion.
        let n = 200_000;
        let chain: Vec<Vec<usize>> = (0..n).map(|i| vec![(i + 1) % n]).collect();
        assert_eq!(components(&chain).iter().map(Vec::len).collect::<Vec<_>>(), vec![n]);
    }

    /// A drawing whose blocks `CHAIN0` .. `CHAIN{n-1}` each hold one block reference to the next,
    /// closing back on `CHAIN0`, plus a separate `ALONE` block with one line.
    fn chain(n: usize) -> Drawing {
        let mut d = Drawing::default();
        for i in 0..n {
            let mut b = Block::new(&format!("CHAIN{i}"));
            let next = format!("CHAIN{}", (i + 1) % n);
            b.entities.push(Entity::new(Handle(0x100 + i as u64), EntityKind::Insert(Insert { block: next, ..Insert::default() })));
            d.blocks.insert(b.name.clone(), std::sync::Arc::new(b));
        }
        let mut alone = Block::new("ALONE");
        alone.entities.push(Entity::new(Handle(0x900), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
        d.blocks.insert(alone.name.clone(), std::sync::Arc::new(alone));
        d
    }

    #[test]
    fn one_cache_counts_the_graph_once_and_remembers_a_refusal() {
        let d = chain(24);
        let loops = BlockLoops::new();
        let before = estimate_count();
        let want = whole_graph_work_up_to(&d, usize::MAX).expect("the small chain has an exact count");
        assert_eq!(loops.whole_graph_estimate_with(&d, usize::MAX), Some(want));
        assert_eq!(loops.whole_graph_estimate_with(&d, usize::MAX), Some(want), "a second question reads the same answer");
        assert_eq!(estimate_count() - before, 1, "the graph is counted once per cache");
        let refused = BlockLoops::new();
        let before = estimate_count();
        assert_eq!(refused.whole_graph_estimate_with(&d, 1), None, "a count past the allowance is refused");
        assert_eq!(refused.whole_graph_estimate_with(&d, usize::MAX), None, "the refusal is remembered");
        assert_eq!(estimate_count() - before, 1, "a refusal is not counted again for a later, larger allowance");
    }

    #[test]
    fn a_whole_graphics_list_is_refused_before_it_is_queued() {
        // One kept record draws 100 graphics; the allowance is one block plus one record, far
        // below their count. The estimate must refuse without copying the list into its work
        // list: a list that grew first would allocate (and retain) far past the allowance.
        let mut d = Drawing::default();
        let mut b = Block::new("KEPT");
        let mut kept = cadcraft_doc::Unknown { dxf_type: "ACAD_PROXY_ENTITY".into(), tags: Vec::new(), graphics: Vec::new() };
        for i in 0..100u64 {
            kept.graphics.push(Entity::new(Handle(0x2000 + i), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
        }
        b.entities.push(Entity::new(Handle(0x1000), EntityKind::Unknown(kept)));
        d.blocks.insert("KEPT".into(), std::sync::Arc::new(b));
        assert_eq!(whole_graph_work_up_to(&d, 10), None, "the list is refused at the allowance");
        assert!(longest_pending_graphics() <= 10, "the pending list never grows past the allowance: {}", longest_pending_graphics());
        // The same record settles exactly when the allowance covers it.
        assert_eq!(whole_graph_work_up_to(&d, 102), Some(102));
    }

    #[test]
    fn a_short_chain_settles_nearby_and_the_whole_graph_is_searched_once() {
        let d = chain(24);
        let zero = d.block("CHAIN0").expect("CHAIN0");
        let last = d.block("CHAIN23").expect("CHAIN23");
        let alone = d.block("ALONE").expect("ALONE");
        // CHAIN23 refers straight back to CHAIN0, so the short search settles it.
        assert_eq!(BlockLoops::nearby(&d, zero, last), Some(true));
        // ALONE draws no block, so it does not lead back to CHAIN0.
        assert_eq!(BlockLoops::nearby(&d, zero, alone), Some(false));
        // Far around the loop the short search cannot settle it; the whole graph does, once.
        let second = d.block("CHAIN1").expect("CHAIN1");
        assert_eq!(BlockLoops::nearby(&d, zero, second), None);
        let loops = BlockLoops::new();
        assert!(!loops.initialised());
        assert!(loops.leads_back(&d, zero, second), "both blocks lie on the one loop");
        assert!(loops.initialised());
        assert!(loops.leads_back(&d, zero, second), "a second question reads the same answer");
        assert!(BlockLoops::whole_graph_work(&d) >= d.blocks.len(), "the whole graph is work worth charging");
    }
}
