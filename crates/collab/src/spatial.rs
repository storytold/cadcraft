//! A spatial index over one space's entity bounds, so a large drawing streams the area a peer
//! looks at instead of the whole space (TASK.md §7).
//!
//! A page names candidates, not an answer: the entities whose boxes meet the area, in draw order.
//! The caller runs its own exact test on each, as the engine's picking does. Two kinds of entity
//! have no box to place in the grid — a ray or an xline (the drawing extents leave them out) and a
//! box too large to claim grid cells cheaply — and both are offered on every query rather than
//! dropped: a missed infinite line is a hole in the view, an extra candidate costs one test.
//!
//! The cursor is the number of candidates already delivered, so pages of one query never repeat
//! an entity. The index belongs to one state of the drawing: after any change the caller builds a
//! new index, which is also the moment to start the cursor over, because the candidate order is
//! the drawing's draw order and a change can move it.

use std::collections::BTreeMap;

use cadcraft_doc::geom::{Bounds2, Vec2};
use cadcraft_doc::{BlockBoundsCache, Drawing, Entity, EntityKind, Handle, Space, entity_bounds_cached};

/// Entities one page carries when the caller asks for the default.
pub const VISIBLE_AREA_PAGE: usize = 256;

/// Grid cells one axis is sized for: the drawing spreads over at most this many.
const GRID_AXIS: usize = 256;

/// Boxes claiming more cells than this are kept as wide candidates and tested on every query.
const MAX_CELLS: f64 = 4096.0;

/// One visible-area page: candidates in draw order, and where the next page starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisibleAreaPage {
    /// The entities whose boxes meet the area, in draw order.
    pub handles: Vec<Handle>,
    /// How many candidates the area has in this space.
    pub matches: usize,
    /// The cursor after this page; `None` on the last one.
    pub next: Option<usize>,
}

/// The entities of one space in a uniform grid of their boxes.
#[derive(Clone, Debug)]
pub struct VisibleAreaIndex {
    handles: Vec<Handle>,
    bounds: Vec<Bounds2>,
    grid: BTreeMap<(i64, i64), Vec<u32>>,
    /// Boxes too wide for the grid: tested on every query.
    wide: Vec<u32>,
    /// Rays and xlines, which the extents leave out: offered on every query.
    infinite: Vec<u32>,
    cell: f64,
    origin: Vec2,
}

impl VisibleAreaIndex {
    /// Index `space` of `drawing`. A space the drawing does not have is an empty index.
    pub fn build(drawing: &Drawing, space: &Space) -> Self {
        let entities: Vec<&Entity> = match drawing.space(space) {
            Some(store) => store.iter().map(|entity| entity.as_ref()).collect(),
            None => Vec::new(),
        };
        let mut cache = BlockBoundsCache::default();
        let mut handles = Vec::with_capacity(entities.len());
        let mut bounds = Vec::with_capacity(entities.len());
        let mut extent = Bounds2::EMPTY;
        let mut infinite = Vec::new();
        for (index, entity) in entities.iter().enumerate() {
            let index = u32::try_from(index).unwrap_or(u32::MAX);
            let box_ = entity_bounds_cached(drawing, entity, 0, &mut cache);
            if box_.is_empty() {
                if matches!(entity.kind, EntityKind::Ray(_) | EntityKind::XLine(_)) {
                    infinite.push(index);
                }
            } else {
                extent = extent.union(&box_);
            }
            handles.push(entity.handle);
            bounds.push(box_);
        }
        let span = extent.width().max(extent.height());
        let cell = if span.is_finite() && span > 0.0 { span / GRID_AXIS as f64 } else { 1.0 };
        let origin = if extent.is_empty() { Vec2::ZERO } else { extent.min };
        let mut index = VisibleAreaIndex { handles, bounds, grid: BTreeMap::new(), wide: Vec::new(), infinite, cell, origin };
        for entity in 0..index.bounds.len() {
            let entity = u32::try_from(entity).unwrap_or(u32::MAX);
            index.place(entity);
        }
        index
    }

    /// How many entities the space holds; a page never names more.
    pub fn len(&self) -> usize {
        self.handles.len()
    }

    /// Whether the space had no entities to index.
    pub fn is_empty(&self) -> bool {
        self.handles.is_empty()
    }

    /// The cell a coordinate falls in; `f64` saturates, so a huge coordinate lands far away
    /// instead of wrapping.
    fn cell_of(&self, p: Vec2) -> (i64, i64) {
        (((p.x - self.origin.x) / self.cell).floor() as i64, ((p.y - self.origin.y) / self.cell).floor() as i64)
    }

    /// Put one entity's box in the grid, or keep it as a wide candidate.
    fn place(&mut self, entity: u32) {
        let Some(box_) = self.bounds.get(entity as usize).copied() else {
            return;
        };
        if box_.is_empty() {
            return;
        }
        if !(box_.min.x.is_finite() && box_.min.y.is_finite() && box_.max.x.is_finite() && box_.max.y.is_finite()) {
            self.wide.push(entity);
            return;
        }
        let (x0, y0) = self.cell_of(box_.min);
        let (x1, y1) = self.cell_of(box_.max);
        let cells = (x1.saturating_sub(x0).saturating_add(1) as f64) * (y1.saturating_sub(y0).saturating_add(1) as f64);
        if !cells.is_finite() || cells > MAX_CELLS {
            self.wide.push(entity);
            return;
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                self.grid.entry((x, y)).or_default().push(entity);
            }
        }
    }

    /// One page of the entities whose boxes meet `area`, starting `after` candidates in.
    ///
    /// `cap` bounds the page; zero asks for nothing and is the last page. The candidates are in
    /// draw order, so a caller that follows `next` until `None` sees each entity once.
    pub fn page(&self, area: &Bounds2, after: usize, cap: usize) -> VisibleAreaPage {
        let mut candidates = self.candidates(area);
        candidates.sort_unstable();
        candidates.dedup();
        let matches = candidates.len();
        if cap == 0 || after >= matches {
            return VisibleAreaPage { handles: Vec::new(), matches, next: None };
        }
        let end = after.saturating_add(cap).min(matches);
        let handles = candidates[after..end].iter().filter_map(|entity| self.handles.get(*entity as usize).copied()).collect();
        VisibleAreaPage { handles, matches, next: (end < matches).then_some(end) }
    }

    /// The entity indices the area may meet: grid cells, wide boxes and infinite entities.
    fn candidates(&self, area: &Bounds2) -> Vec<u32> {
        if area.is_empty() {
            return Vec::new();
        }
        let mut candidates = Vec::new();
        if let Some((x0, y0, x1, y1)) = self.area_cells(area).filter(|(x0, y0, x1, y1)| cells_are_small(*x0, *y0, *x1, *y1)) {
            for (_, bucket) in self.grid.range((x0, y0)..=(x1, y1)) {
                candidates.extend_from_slice(bucket);
            }
        } else {
            // An area over many cells is cheaper scanned: every box is one test.
            candidates.extend((0..self.bounds.len()).filter_map(|entity| u32::try_from(entity).ok()));
        }
        candidates.retain(|entity| self.bounds.get(*entity as usize).is_some_and(|box_| box_.intersects(area)));
        candidates.extend(self.wide.iter().copied().filter(|entity| self.bounds.get(*entity as usize).is_some_and(|box_| box_.intersects(area))));
        candidates.extend(self.infinite.iter().copied());
        candidates
    }

    /// The cell range an area covers, when its corners are finite.
    fn area_cells(&self, area: &Bounds2) -> Option<(i64, i64, i64, i64)> {
        if !(area.min.x.is_finite() && area.min.y.is_finite() && area.max.x.is_finite() && area.max.y.is_finite()) {
            return None;
        }
        let (x0, y0) = self.cell_of(area.min);
        let (x1, y1) = self.cell_of(area.max);
        Some((x0, y0, x1, y1))
    }
}

/// Whether a cell range is small enough to walk instead of scanning every box.
fn cells_are_small(x0: i64, y0: i64, x1: i64, y1: i64) -> bool {
    let cells = (x1.saturating_sub(x0).saturating_add(1) as f64) * (y1.saturating_sub(y0).saturating_add(1) as f64);
    cells.is_finite() && cells <= MAX_CELLS
}

#[cfg(test)]
mod tests {
    use cadcraft_doc::geom::{Bounds2, Vec2, Vec3};
    use cadcraft_doc::{Common, Drawing, EntityKind, Handle, Layout, Line, RayLine, Space};

    use super::{VISIBLE_AREA_PAGE, VisibleAreaIndex};

    fn line(drawing: &mut Drawing, space: &Space, a: (f64, f64), b: (f64, f64)) -> Handle {
        drawing.add(space, Common::default(), EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })).expect("a line")
    }

    fn area(min: (f64, f64), max: (f64, f64)) -> Bounds2 {
        Bounds2::new(Vec2::new(min.0, min.1), Vec2::new(max.0, max.1))
    }

    /// Follow `next` from the first page and collect what each page named, plus page sizes.
    fn pages(index: &VisibleAreaIndex, area: &Bounds2, cap: usize) -> (Vec<Handle>, Vec<usize>) {
        let mut handles = Vec::new();
        let mut sizes = Vec::new();
        let mut after = 0;
        loop {
            let page = index.page(area, after, cap);
            sizes.push(page.handles.len());
            handles.extend(page.handles);
            match page.next {
                Some(next) => {
                    assert!(next > after, "the cursor moves forward");
                    assert_eq!(page.matches, index.page(area, 0, 0).matches, "the candidate count is the query's, not the page's");
                    after = next;
                }
                None => break,
            }
        }
        (handles, sizes)
    }

    #[test]
    fn pages_cover_one_cluster_once_and_leave_the_other_out() {
        let mut drawing = Drawing::new_metric();
        let mut left = Vec::new();
        for index in 0..600 {
            let x = index as f64;
            left.push(line(&mut drawing, &Space::Model, (x, 0.0), (x, 1.0)));
        }
        for index in 0..300 {
            let x = index as f64;
            line(&mut drawing, &Space::Model, (x, 1000.0), (x, 1001.0));
        }
        let index = VisibleAreaIndex::build(&drawing, &Space::Model);
        assert_eq!(index.len(), 900);

        let (handles, sizes) = pages(&index, &area((-0.5, -0.5), (599.5, 1.5)), 64);
        assert_eq!(handles, left, "the pages carry the left cluster in draw order and nothing else");
        assert_eq!(sizes.iter().sum::<usize>(), 600);
        assert!(sizes.iter().all(|size| *size <= 64), "a page never exceeds its cap: {sizes:?}");

        let (other, _) = pages(&index, &area((-0.5, 999.5), (299.5, 1001.5)), VISIBLE_AREA_PAGE);
        assert_eq!(other.len(), 300);
        let draw_order: Vec<Handle> =
            drawing.space(&Space::Model).map(|store| store.iter().map(|entity| entity.handle).collect()).unwrap_or_default();
        assert_eq!(other.first().copied(), draw_order.get(600).copied(), "the second cluster keeps its place in the draw order");
    }

    #[test]
    fn an_empty_area_and_a_finished_cursor_name_nothing() {
        let mut drawing = Drawing::new_metric();
        line(&mut drawing, &Space::Model, (0.0, 0.0), (1.0, 1.0));
        let index = VisibleAreaIndex::build(&drawing, &Space::Model);
        assert_eq!(index.page(&Bounds2::EMPTY, 0, 10).matches, 0);
        assert_eq!(index.page(&Bounds2::EMPTY, 0, 10).handles, Vec::new());
        let all = index.page(&area((-1.0, -1.0), (2.0, 2.0)), 0, 10);
        assert_eq!(all.matches, 1);
        assert_eq!(index.page(&area((-1.0, -1.0), (2.0, 2.0)), all.matches, 10).handles, Vec::new());
        assert_eq!(index.page(&area((-1.0, -1.0), (2.0, 2.0)), 0, 0).handles, Vec::new());
    }

    #[test]
    fn a_ray_is_a_candidate_of_every_area_and_a_paper_space_has_its_own_entities() {
        let mut drawing = Drawing::new_metric();
        let ray = drawing
            .add(&Space::Model, Common::default(), EntityKind::XLine(RayLine { base: Vec3::ZERO, dir: Vec3::new(1.0, 0.0, 0.0) }))
            .expect("an xline");
        drawing.layouts.push(Layout::new("Sheet", 1));
        let paper = Space::Paper("Sheet".into());
        let paper_line =
            drawing.add(&paper, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 1.0, 0.0) })).expect("a paper line");

        let model = VisibleAreaIndex::build(&drawing, &Space::Model);
        assert_eq!(model.page(&area((10.0, 10.0), (11.0, 11.0)), 0, 8).handles, vec![ray], "an infinite line has no box, yet is a candidate");
        let sheet = VisibleAreaIndex::build(&drawing, &Space::Paper("Sheet".into()));
        assert_eq!(sheet.len(), 1);
        assert_eq!(sheet.page(&area((-0.5, -0.5), (0.5, 0.5)), 0, 8).handles, vec![paper_line]);
        assert!(VisibleAreaIndex::build(&drawing, &Space::Paper("Absent".into())).is_empty());
    }
}
