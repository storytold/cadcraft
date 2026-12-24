//! A viewport's outline on the sheet: which objects lie inside it, and trimming those that don't.

use cadcraft_doc::{ClipBoundary, Drawing, Entity, EntityKind, Handle, MAX_CLIP_VERTICES};
use cadcraft_geom::{Bounds2, Line, Segment, Vec2, line_line, point_in_polygon};

use crate::cmd::modify::{inherit, trim_kind};

/// Most (object segment, outline edge) pairs one look at an object tests; a denser object is
/// clipped instead.
const MAX_PAIRS: usize = 2_000_000;
/// Most stretches trimmed from one object; past it the object is clipped instead.
const MAX_CUTS: usize = 256;
/// Most tests of an outline's edges for a whole export. Past it, objects near the edge of a
/// viewport are clipped without looking whether they cross it, which shows the same.
pub(super) const MAX_TESTS: usize = 1 << 30;

/// Where an object lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Where {
    Outside,
    Inside,
    Across,
}

pub(super) struct Region {
    /// The outline's corners, the first not repeated.
    outline: Vec<Vec2>,
    bounds: Bounds2,
    rectangle: bool,
}

/// What [`Region::outside`] finds of an object.
enum Found {
    AllInside,
    AllOutside,
    /// A point of the object in the middle of a stretch outside.
    Part(Vec2),
}

impl Region {
    pub(super) fn rectangle(b: Bounds2) -> Region {
        Region { outline: b.corners().to_vec(), bounds: b, rectangle: true }
    }

    pub(super) fn polygon(points: &[Vec2]) -> Option<Region> {
        let ok = (3..=MAX_CLIP_VERTICES).contains(&points.len()) && points.iter().all(|p| p.is_finite());
        ok.then(|| Region { outline: points.to_vec(), bounds: Bounds2::from_points(points.iter().copied()), rectangle: false })
    }

    pub(super) fn bounds(&self) -> &Bounds2 {
        &self.bounds
    }

    /// The outline as the clip of a block.
    pub(super) fn clip(&self) -> ClipBoundary {
        ClipBoundary::new(if self.rectangle { vec![self.bounds.min, self.bounds.max] } else { self.outline.clone() })
    }

    fn edges(&self) -> impl Iterator<Item = Line> + '_ {
        self.outline.iter().zip(self.outline.iter().cycle().skip(1)).map(|(a, b)| Line::new(*a, *b))
    }

    /// Where an object in box `b` lies; `Across` too when only its box reaches the edge.
    /// `tests` counts the edges tested ([`MAX_TESTS`]).
    pub(super) fn find(&self, b: &Bounds2, tests: &mut usize) -> Where {
        if !b.intersects(&self.bounds) {
            return Where::Outside;
        }
        if self.rectangle {
            // Drawn up to the edge is inside: rounding must not cut a frame drawn on it.
            let slack = 1e-9 * (self.bounds.width() + self.bounds.height());
            return if self.bounds.expand(slack).contains_box(b) { Where::Inside } else { Where::Across };
        }
        *tests = tests.saturating_add(self.outline.len());
        if *tests > MAX_TESTS || self.edges().any(|l| cadcraft_render::clip::clip_segment(l.a, l.b, b).is_some()) {
            return Where::Across;
        }
        if point_in_polygon(&self.outline, b.center()) { Where::Inside } else { Where::Outside }
    }

    /// Inside, or on the outline.
    fn holds(&self, p: Vec2, near: f64) -> bool {
        point_in_polygon(&self.outline, p) || self.edges().any(|l| l.dist(p) <= near)
    }

    /// What of `kind` lies outside, looking at it to within `tol`; `None`: too much to look at.
    fn outside(&self, d: &Drawing, kind: &EntityKind, tol: f64, tests: &mut usize) -> Option<Found> {
        let e = Entity { handle: Handle(0), common: Default::default(), kind: kind.clone() };
        let lines = crate::select::hit_polylines(d, &e, tol);
        let segments: usize = lines.iter().map(Vec::len).sum();
        let pairs = segments.saturating_mul(self.outline.len());
        *tests = tests.saturating_add(pairs);
        if segments == 0 || pairs > MAX_PAIRS || *tests > MAX_TESTS {
            return None;
        }
        let edges: Vec<(Line, Bounds2)> = self.edges().map(|l| (l, Bounds2::from_points([l.a, l.b]))).collect();
        // How much lies inside. A little of it may only be where the object touches the outline.
        let mut inside = 0.0;
        let mut longest: Option<(f64, Vec2)> = None;
        for line in &lines {
            // Where the outline crosses the line, as distances along it.
            let (mut at, mut stops) = (0.0, vec![0.0]);
            let mut walk = Vec::with_capacity(line.len());
            for (a, b) in line.iter().zip(line.iter().skip(1)) {
                let l = Line::new(*a, *b);
                let lb = Bounds2::from_points([*a, *b]);
                walk.push((at, l));
                stops.extend(edges.iter().filter(|(_, eb)| eb.intersects(&lb)).filter_map(|(edge, _)| line_line(&l, edge)).map(|p| at + a.dist(p)));
                at += l.len();
            }
            stops.push(at);
            *tests = tests.saturating_add(stops.len().saturating_mul(self.outline.len()));
            if *tests > MAX_TESTS {
                return None;
            }
            stops.sort_by(f64::total_cmp);
            for (from, to) in stops.iter().zip(stops.iter().skip(1)) {
                let len = to - from;
                let mid = (from + to) / 2.0;
                let n = walk.partition_point(|(start, _)| *start <= mid).saturating_sub(1);
                let Some((start, l)) = walk.get(n) else { continue };
                let p = l.at(((mid - start) / l.len().max(f64::MIN_POSITIVE)).clamp(0.0, 1.0));
                if self.holds(p, 2.0 * tol) {
                    inside += len;
                } else if longest.is_none_or(|(l, _)| len > l) {
                    longest = Some((len, p));
                }
            }
        }
        Some(match longest {
            None => Found::AllInside,
            Some(_) if inside <= 4.0 * tol => Found::AllOutside,
            Some((_, p)) => Found::Part(p),
        })
    }

    /// The parts of `kind` inside, for a line or a curve without width; `None` when it has to be
    /// clipped instead: another kind, or one that TRIM can't cut at the outline.
    pub(super) fn trim(&self, d: &Drawing, kind: &EntityKind, tests: &mut usize) -> Option<Vec<EntityKind>> {
        match kind {
            // Its steps are not sure to show all of it.
            EntityKind::Spline(c) if uneven(c) => return None,
            EntityKind::Line(_) | EntityKind::Arc(_) | EntityKind::Circle(_) | EntityKind::Ellipse(_) | EntityKind::Spline(_) => {}
            EntityKind::LwPolyline(p) if width(p) == 0.0 => {}
            _ => return None,
        }
        // A hundred-thousandth of the outline: a hundredth of a millimetre on the largest sheets.
        let tol = 1e-5 * self.bounds.width().max(self.bounds.height());
        let edges: Vec<Segment> = self.edges().map(Segment::Line).collect();
        let (mut todo, mut done) = (vec![kind.clone()], Vec::new());
        for _ in 0..MAX_CUTS {
            let Some(k) = todo.pop() else { return Some(done) };
            match self.outside(d, &k, tol, tests)? {
                Found::AllInside => done.push(k),
                Found::AllOutside => {}
                Found::Part(pick) => {
                    let pieces = trim_kind(&k, pick, false, &edges).ok()??;
                    // The first piece is looked at first, so the parts keep the object's order.
                    todo.extend(pieces.into_iter().rev().map(|p| inherit(&k, p)));
                }
            }
        }
        None
    }
}

/// Whether the weights of a spline differ so much that it can run far between two points measured on
/// it: with a weight a hundred times another, or one that is zero or less.
fn uneven(c: &cadcraft_geom::Spline) -> bool {
    let (least, most) = c.weights.iter().fold((f64::INFINITY, 0.0_f64), |(a, b), w| (a.min(*w), b.max(*w)));
    !c.weights.is_empty() && !(c.weights.iter().all(|w| w.is_finite()) && least > 0.0 && most <= 100.0 * least)
}

/// The greatest width of a polyline.
pub(super) fn width(p: &cadcraft_doc::LwPolyline) -> f64 {
    p.vertices.iter().flat_map(|v| [v.start_width, v.end_width]).fold(p.const_width, f64::max)
}
