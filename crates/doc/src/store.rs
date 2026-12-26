//! A copy-on-write entity store with draw order.
//!
//! Entities live in chunks (`Arc<Vec<Arc<Entity>>>`) in draw order, and a sharded handle index
//! maps each handle to the stable id of its chunk. Cloning a store (an undo snapshot) copies
//! only the chunk and shard pointers; an edit copies one chunk and one shard.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Entity, Handle};

const CHUNK_MAX: usize = 1024;
const SHARDS: usize = 64;

/// A content token no store has had: one count for the process (a `u64` does not run out).
fn next_token() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug, Default)]
struct Chunk {
    id: u32,
    items: Vec<Arc<Entity>>,
}

#[derive(Clone, Debug)]
pub struct EntityStore {
    chunks: Vec<Arc<Chunk>>,
    shards: Vec<Arc<HashMap<Handle, u32>>>,
    len: usize,
    next_chunk: u32,
    /// This state of the entities ([`EntityStore::content_token`]). Not part of [`PartialEq`].
    token: u64,
}

impl Default for EntityStore {
    fn default() -> Self {
        EntityStore {
            chunks: Vec::new(),
            shards: (0..SHARDS).map(|_| Arc::new(HashMap::new())).collect(),
            len: 0,
            next_chunk: 0,
            token: next_token(),
        }
    }
}

impl PartialEq for EntityStore {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().zip(other.iter()).all(|(a, b)| a == b)
    }
}

fn shard_of(h: Handle) -> usize {
    // Fibonacci hashing spreads sequential handles across shards.
    ((h.0.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize) % SHARDS
}

/// Where the item whose key is `want` stands. Chunk ids and handles are given in growing order, so
/// in most drawings they stand in it and a binary search finds them. Draw-order edits and files that
/// keep their handles in another order break it: what the search misses is looked for one by one.
fn position_near_order<T, K: Ord + Copy>(items: &[T], want: K, key: impl Fn(&T) -> K) -> Option<usize> {
    items.binary_search_by_key(&want, &key).ok().or_else(|| items.iter().position(|x| key(x) == want))
}

/// Where `h` stands in a chunk.
fn item_pos(items: &[Arc<Entity>], h: Handle) -> Option<usize> {
    position_near_order(items, h, |e| e.handle)
}

impl EntityStore {
    pub fn new() -> Self {
        Self::default()
    }
    /// A number for this state of the entities: a clone has it too, and every edit gives the
    /// store a number no store has had, so two stores with one token hold the same entities in
    /// the same order. What is derived from the entities (a block's ATTDEFs by tag) can be kept
    /// under it. Not part of [`PartialEq`]: equal stores can have different tokens.
    pub fn content_token(&self) -> u64 {
        self.token
    }
    /// The entities are about to change: a new token.
    fn edited(&mut self) {
        self.token = next_token();
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// Iterate in draw order.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Entity>> + '_ {
        self.chunks.iter().flat_map(|c| c.items.iter())
    }
    /// Iterate from the top of the draw order down.
    pub fn iter_rev(&self) -> impl Iterator<Item = &Arc<Entity>> + '_ {
        self.chunks.iter().rev().flat_map(|c| c.items.iter().rev())
    }
    pub fn handles(&self) -> Vec<Handle> {
        self.iter().map(|e| e.handle).collect()
    }
    pub fn contains(&self, h: Handle) -> bool {
        self.chunk_id(h).is_some()
    }
    fn chunk_id(&self, h: Handle) -> Option<u32> {
        self.shards.get(shard_of(h)).and_then(|s| s.get(&h).copied())
    }
    fn chunk_pos(&self, id: u32) -> Option<usize> {
        position_near_order(&self.chunks, id, |c| c.id)
    }
    pub fn get(&self, h: Handle) -> Option<&Arc<Entity>> {
        let pos = self.chunk_pos(self.chunk_id(h)?)?;
        let items = &self.chunks.get(pos)?.items;
        items.get(item_pos(items, h)?)
    }
    fn set_index(&mut self, h: Handle, chunk: Option<u32>) {
        if let Some(shard) = self.shards.get_mut(shard_of(h)) {
            let m = Arc::make_mut(shard);
            match chunk {
                Some(c) => {
                    m.insert(h, c);
                }
                None => {
                    m.remove(&h);
                }
            }
        }
    }
    fn new_chunk(&mut self) -> Arc<Chunk> {
        let id = self.next_chunk;
        self.next_chunk = self.next_chunk.wrapping_add(1);
        Arc::new(Chunk { id, items: Vec::with_capacity(64) })
    }
    /// Append on top of the draw order. Replaces an entity with the same handle in place.
    pub fn push(&mut self, e: Entity) {
        if self.contains(e.handle) {
            self.replace(e);
            return;
        }
        self.edited();
        let needs_new = self.chunks.last().is_none_or(|c| c.items.len() >= CHUNK_MAX);
        if needs_new {
            let c = self.new_chunk();
            self.chunks.push(c);
        }
        let h = e.handle;
        let Some(last) = self.chunks.last_mut() else { return };
        let chunk = Arc::make_mut(last);
        chunk.items.push(Arc::new(e));
        let id = chunk.id;
        self.set_index(h, Some(id));
        self.len += 1;
    }
    /// Insert at the bottom of the draw order.
    pub fn push_front(&mut self, e: Entity) {
        if self.contains(e.handle) {
            self.replace(e);
            return;
        }
        self.edited();
        let needs_new = self.chunks.first().is_none_or(|c| c.items.len() >= CHUNK_MAX);
        if needs_new {
            let c = self.new_chunk();
            self.chunks.insert(0, c);
        }
        let h = e.handle;
        let Some(first) = self.chunks.first_mut() else { return };
        let chunk = Arc::make_mut(first);
        chunk.items.insert(0, Arc::new(e));
        let id = chunk.id;
        self.set_index(h, Some(id));
        self.len += 1;
    }
    /// Replace the entity with the same handle, keeping its draw position. Returns false if absent.
    pub fn replace(&mut self, e: Entity) -> bool {
        let Some(id) = self.chunk_id(e.handle) else { return false };
        let Some(pos) = self.chunk_pos(id) else { return false };
        self.edited();
        let Some(c) = self.chunks.get_mut(pos) else { return false };
        let chunk = Arc::make_mut(c);
        if let Some(slot) = item_pos(&chunk.items, e.handle).and_then(|i| chunk.items.get_mut(i)) {
            *slot = Arc::new(e);
            true
        } else {
            false
        }
    }
    pub fn remove(&mut self, h: Handle) -> Option<Arc<Entity>> {
        let id = self.chunk_id(h)?;
        let pos = self.chunk_pos(id)?;
        self.edited();
        let c = self.chunks.get_mut(pos)?;
        let chunk = Arc::make_mut(c);
        let i = item_pos(&chunk.items, h)?;
        let e = chunk.items.remove(i);
        let empty = chunk.items.is_empty();
        if empty {
            self.chunks.remove(pos);
        }
        self.set_index(h, None);
        self.len = self.len.saturating_sub(1);
        Some(e)
    }
    /// Modify an entity in place through a closure (copy-on-write).
    pub fn modify<F: FnOnce(&mut Entity)>(&mut self, h: Handle, f: F) -> bool {
        let Some(id) = self.chunk_id(h) else { return false };
        let Some(pos) = self.chunk_pos(id) else { return false };
        self.edited();
        let Some(c) = self.chunks.get_mut(pos) else { return false };
        let chunk = Arc::make_mut(c);
        match item_pos(&chunk.items, h).and_then(|i| chunk.items.get_mut(i)) {
            Some(slot) => {
                f(Arc::make_mut(slot));
                true
            }
            None => false,
        }
    }
    /// Changes many entities in one pass: `take` is asked about every entity, in draw order, and
    /// each one it answers for is given the answer by `put`. Unlike calling [`modify`](Self::modify)
    /// per handle, nothing is looked up, and only the chunks that hold a changed entity are copied.
    /// Returns how many entities were changed.
    pub fn modify_each<T>(&mut self, mut take: impl FnMut(&Entity) -> Option<T>, mut put: impl FnMut(&mut Entity, T)) -> usize {
        let (mut n, mut edited) = (0, false);
        for at in 0..self.chunks.len() {
            let Some(c) = self.chunks.get(at) else { break };
            let changes: Vec<(usize, T)> = c.items.iter().enumerate().filter_map(|(i, e)| Some((i, take(e)?))).collect();
            if changes.is_empty() {
                continue;
            }
            // Marked edited before the first change, as `modify` does: should `put` panic part
            // way, the store still differs from a copy taken before.
            if !edited {
                self.edited();
                edited = true;
            }
            let Some(c) = self.chunks.get_mut(at) else { break };
            let chunk = Arc::make_mut(c);
            for (i, v) in changes {
                if let Some(slot) = chunk.items.get_mut(i) {
                    put(Arc::make_mut(slot), v);
                    n += 1;
                }
            }
        }
        n
    }
    pub fn bring_to_front(&mut self, h: Handle) -> bool {
        match self.remove(h) {
            Some(e) => {
                self.push(Arc::unwrap_or_clone(e));
                true
            }
            None => false,
        }
    }
    pub fn send_to_back(&mut self, h: Handle) -> bool {
        match self.remove(h) {
            Some(e) => {
                self.push_front(Arc::unwrap_or_clone(e));
                true
            }
            None => false,
        }
    }
    /// The objects directly under and above `h` in the draw order (None at the bottom or the
    /// top), when `h` is here.
    pub fn neighbours(&self, h: Handle) -> Option<(Option<Handle>, Option<Handle>)> {
        let pos = self.chunk_pos(self.chunk_id(h)?)?;
        let items = &self.chunks.get(pos)?.items;
        let i = item_pos(items, h)?;
        let below = match i.checked_sub(1) {
            Some(j) => items.get(j),
            None => pos.checked_sub(1).and_then(|p| self.chunks.get(p)).and_then(|c| c.items.last()),
        };
        let above = items.get(i + 1).or_else(|| self.chunks.get(pos + 1).and_then(|c| c.items.first()));
        Some((below.map(|e| e.handle), above.map(|e| e.handle)))
    }
    /// Move `h` directly above (`above`) or under `anchor` in the draw order. False (and nothing
    /// moves) when either is absent or they are the same object.
    pub fn move_next_to(&mut self, h: Handle, anchor: Handle, above: bool) -> bool {
        if h == anchor || !self.contains(anchor) {
            return false;
        }
        let Some(e) = self.remove(h) else { return false };
        let at = self.chunk_id(anchor).and_then(|id| Some((id, self.chunk_pos(id)?)));
        let Some((id, pos)) = at else {
            // Unreachable in practice (the anchor was present); keep the object on top.
            self.push(Arc::unwrap_or_clone(e));
            return false;
        };
        self.edited();
        let Some(c) = self.chunks.get_mut(pos) else {
            // Unreachable in practice too; never lose the object.
            self.push(Arc::unwrap_or_clone(e));
            return false;
        };
        let chunk = Arc::make_mut(c);
        let i = item_pos(&chunk.items, anchor).unwrap_or(chunk.items.len());
        let i = if above { (i + 1).min(chunk.items.len()) } else { i };
        chunk.items.insert(i, e);
        let split = chunk.items.len() > 2 * CHUNK_MAX;
        self.set_index(h, Some(id));
        self.len += 1;
        if split {
            self.split_chunk(pos);
        }
        true
    }
    /// Split an oversized chunk in two, keeping the order.
    fn split_chunk(&mut self, pos: usize) {
        let mut fresh = self.new_chunk();
        let Some(c) = self.chunks.get_mut(pos) else { return };
        let chunk = Arc::make_mut(c);
        let tail = chunk.items.split_off(chunk.items.len() / 2);
        let new = Arc::make_mut(&mut fresh);
        new.items = tail;
        let (id, moved): (u32, Vec<Handle>) = (new.id, new.items.iter().map(|e| e.handle).collect());
        self.chunks.insert(pos + 1, fresh);
        for h in moved {
            self.set_index(h, Some(id));
        }
    }
    /// Reorder the whole store by a key (stable: equal keys keep their order).
    pub fn sort_by_key<K: Ord>(&mut self, mut key: impl FnMut(&Entity) -> K) {
        let mut items: Vec<Arc<Entity>> = self.iter().cloned().collect();
        items.sort_by_cached_key(|e| key(e));
        *self = EntityStore::default();
        for e in items {
            let needs_new = self.chunks.last().is_none_or(|c| c.items.len() >= CHUNK_MAX);
            if needs_new {
                let c = self.new_chunk();
                self.chunks.push(c);
            }
            let h = e.handle;
            let Some(last) = self.chunks.last_mut() else { return };
            let chunk = Arc::make_mut(last);
            chunk.items.push(e);
            let id = chunk.id;
            self.set_index(h, Some(id));
            self.len += 1;
        }
    }
    /// True when `other` shares every chunk with `self` (same draw order, same entities). Holding
    /// a clone of a store makes this exact: any edit to the original copies the touched chunk.
    pub fn same_as(&self, other: &EntityStore) -> bool {
        self.len == other.len && self.chunks.len() == other.chunks.len() && self.chunks.iter().zip(&other.chunks).all(|(a, b)| Arc::ptr_eq(a, b))
    }
    /// The chunks in draw order as (identity key, entities). A key is stable for as long as any
    /// clone of this store is alive and changes whenever the chunk is edited (copy-on-write), so
    /// caches holding a clone can reuse per-chunk work.
    pub fn chunk_slices(&self) -> impl Iterator<Item = (usize, &[Arc<Entity>])> + '_ {
        self.chunks.iter().map(|c| (Arc::as_ptr(c) as usize, c.items.as_slice()))
    }
    /// The last entity in draw order (AutoCAD's "Last" selection).
    pub fn last(&self) -> Option<&Arc<Entity>> {
        self.chunks.last().and_then(|c| c.items.last())
    }
    /// Where `h` is in the draw order (0 at the bottom, the order [`EntityStore::iter`] takes),
    /// when it is here. It looks at each chunk's length and searches only `h`'s own chunk.
    pub fn position(&self, h: Handle) -> Option<usize> {
        let id = self.chunk_id(h)?;
        let mut below = 0usize;
        for c in &self.chunks {
            if c.id == id {
                return c.items.iter().position(|e| e.handle == h).map(|i| below + i);
            }
            below += c.items.len();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntityKind, Point};
    use cadcraft_geom::Vec2;

    /// `modify_each` changes the entities it is given changes for, in draw order, and nothing
    /// else: the others keep their order and contents, and a copy taken before (an undo
    /// snapshot) is untouched.
    #[test]
    fn modify_each_changes_only_what_it_is_given() {
        let mut s = EntityStore::new();
        for h in 1..=3000 {
            s.push(ent(h));
        }
        let before = s.clone();
        let token = s.content_token();
        let mut asked = Vec::new();
        let n = s.modify_each(
            |e| {
                asked.push(e.handle.0);
                (e.handle.0 % 7 == 0).then_some((e.handle.0 % 200) as u8 + 1)
            },
            |e, c| e.common.color = cadcraft_color::Color::Index(c),
        );
        assert_eq!(n, 3000 / 7);
        assert_eq!(asked, (1..=3000).collect::<Vec<u64>>(), "every entity, in draw order");
        for (e, old) in s.iter().zip(before.iter()) {
            assert_eq!(e.handle, old.handle);
            if e.handle.0 % 7 == 0 {
                assert_eq!(e.common.color, cadcraft_color::Color::Index((e.handle.0 % 200) as u8 + 1));
            } else {
                assert_eq!(e, old);
            }
        }
        assert!(before.iter().all(|e| e.common.color == ent(e.handle.0).common.color), "the copy is untouched");
        assert_ne!(s.content_token(), token);
        let token = s.content_token();
        assert_eq!(s.modify_each(|_| None::<()>, |_, ()| {}), 0);
        assert_eq!(s.content_token(), token, "nothing changed");
    }

    fn ent(h: u64) -> Entity {
        Entity::new(Handle(h), EntityKind::Point(Point { p: Vec2::new(h as f64, 0.0).to3(0.0), angle: 0.0 }))
    }

    /// One token per state of the entities: shared by clones, new after every kind of edit, and
    /// different for copies edited apart (#1660's ATTDEF index is kept by it).
    #[test]
    fn a_content_token_names_one_state_of_the_entities() {
        let mut a = EntityStore::new();
        for h in 1..=3 {
            a.push(ent(h));
        }
        assert_eq!(a.clone().content_token(), a.content_token(), "a clone holds the same entities");
        let (mut b, mut c) = (a.clone(), a.clone());
        assert!(b.modify(Handle(1), |e| e.common.layer = "B".into()));
        assert!(c.modify(Handle(1), |e| e.common.layer = "C".into()));
        assert_ne!(b.content_token(), c.content_token(), "copies edited apart");
        assert_ne!(b.content_token(), a.content_token());
        let edits: [fn(&mut EntityStore); 8] = [
            |s| s.push(ent(9)),
            |s| s.push_front(ent(8)),
            |s| {
                s.replace(ent(2));
            },
            |s| {
                s.remove(Handle(3));
            },
            |s| {
                s.bring_to_front(Handle(1));
            },
            |s| {
                s.send_to_back(Handle(2));
            },
            |s| {
                s.move_next_to(Handle(1), Handle(2), true);
            },
            |s| s.sort_by_key(|e| std::cmp::Reverse(e.handle.0)),
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut s = a.clone();
            edit(&mut s);
            assert_ne!(s.content_token(), a.content_token(), "edit {i}");
        }
    }

    #[test]
    fn push_get_remove() {
        let mut s = EntityStore::new();
        for h in 1..=3000 {
            s.push(ent(h));
        }
        assert_eq!(s.len(), 3000);
        assert!(s.get(Handle(1500)).is_some());
        assert!(s.remove(Handle(1500)).is_some());
        assert!(s.get(Handle(1500)).is_none());
        assert_eq!(s.len(), 2999);
        assert_eq!(s.iter().count(), 2999);
    }

    #[test]
    fn snapshots_are_independent() {
        let mut s = EntityStore::new();
        for h in 1..=10 {
            s.push(ent(h));
        }
        let snap = s.clone();
        s.remove(Handle(3));
        s.modify(Handle(4), |e| e.common.layer = "X".into());
        assert!(snap.get(Handle(3)).is_some());
        assert_eq!(snap.get(Handle(4)).map(|e| e.common.layer.as_str()), Some("0"));
        assert_eq!(s.get(Handle(4)).map(|e| e.common.layer.as_str()), Some("X"));
    }

    #[test]
    fn draw_order_moves() {
        let mut s = EntityStore::new();
        for h in 1..=5 {
            s.push(ent(h));
        }
        s.bring_to_front(Handle(1));
        assert_eq!(s.last().map(|e| e.handle), Some(Handle(1)));
        s.send_to_back(Handle(5));
        assert_eq!(s.iter().next().map(|e| e.handle), Some(Handle(5)));
        assert_eq!(s.len(), 5);
    }

    #[test]
    fn position_follows_the_draw_order_across_chunks() {
        let mut s = EntityStore::new();
        for h in 1..=3000 {
            s.push(ent(h));
        }
        s.send_to_back(Handle(2500));
        s.remove(Handle(10));
        for (i, e) in s.iter().enumerate() {
            assert_eq!(s.position(e.handle), Some(i), "handle {}", e.handle.0);
        }
        assert_eq!(s.position(Handle(2500)), Some(0));
        assert_eq!(s.position(Handle(10)), None, "a removed object has no place");
        assert_eq!(s.position(Handle(9999)), None);
    }

    fn order(s: &EntityStore) -> Vec<u64> {
        s.iter().map(|e| e.handle.0).collect()
    }

    #[test]
    fn move_next_to_and_sort() {
        let mut s = EntityStore::new();
        for h in 1..=5 {
            s.push(ent(h));
        }
        assert!(s.move_next_to(Handle(1), Handle(3), true));
        assert_eq!(order(&s), [2, 3, 1, 4, 5]);
        assert_eq!(s.iter_rev().map(|e| e.handle.0).collect::<Vec<_>>(), [5, 4, 1, 3, 2], "top down");
        assert!(s.move_next_to(Handle(5), Handle(2), false));
        assert_eq!(order(&s), [5, 2, 3, 1, 4]);
        assert!(!s.move_next_to(Handle(5), Handle(5), true));
        assert!(!s.move_next_to(Handle(5), Handle(99), true));
        assert!(!s.move_next_to(Handle(99), Handle(5), true));
        assert_eq!(order(&s), [5, 2, 3, 1, 4]);
        assert_eq!(s.len(), 5);
        s.sort_by_key(|e| e.handle.0 % 2);
        assert_eq!(order(&s), [2, 4, 5, 3, 1]);
        assert!(s.get(Handle(3)).is_some());
    }

    #[test]
    fn move_next_to_splits_big_chunks() {
        let mut s = EntityStore::new();
        for h in 1..=3000 {
            s.push(ent(h));
        }
        // Pile everything into the first chunk, under handle 1.
        for h in 1500..=3000 {
            assert!(s.move_next_to(Handle(h), Handle(1), true));
        }
        assert_eq!(s.len(), 3000);
        assert!(s.chunks.iter().all(|c| c.items.len() <= 2 * CHUNK_MAX));
        let o = order(&s);
        assert_eq!(o.first(), Some(&1));
        assert_eq!(o.get(1), Some(&3000));
        for h in 1..=3000 {
            assert_eq!(s.get(Handle(h)).map(|e| e.handle.0), Some(h));
        }
    }

    #[test]
    fn neighbours_across_chunks() {
        let mut s = EntityStore::new();
        for h in 1..=3000 {
            s.push(ent(h));
        }
        assert_eq!(s.neighbours(Handle(1)), Some((None, Some(Handle(2)))));
        assert_eq!(s.neighbours(Handle(1500)), Some((Some(Handle(1499)), Some(Handle(1501)))));
        // The first and last objects of a chunk look into the chunks next to it.
        let k = CHUNK_MAX as u64;
        assert_eq!(s.neighbours(Handle(k)), Some((Some(Handle(k - 1)), Some(Handle(k + 1)))));
        assert_eq!(s.neighbours(Handle(k + 1)), Some((Some(Handle(k)), Some(Handle(k + 2)))));
        assert_eq!(s.neighbours(Handle(3000)), Some((Some(Handle(2999)), None)));
        assert_eq!(s.neighbours(Handle(9999)), None);
        assert!(s.move_next_to(Handle(3000), Handle(1), false));
        assert_eq!(s.neighbours(Handle(1)), Some((Some(Handle(3000)), Some(Handle(2)))));
        assert_eq!(s.neighbours(Handle(3000)), Some((None, Some(Handle(1)))));
        let mut one = EntityStore::new();
        one.push(ent(7));
        assert_eq!(one.neighbours(Handle(7)), Some((None, None)));
    }
}
