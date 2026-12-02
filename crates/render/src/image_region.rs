//! Painted image-clip boundaries from the renderer's even-odd slab calculation.
//!
//! A stored path can contain retraced spurs, cancelled rings and crossings. Only sides of
//! nonzero filled slabs are painted boundaries. Horizontal sides are interval sums, so a side
//! split into different lengths cancels just as an unsplit side does. Incomplete work or several
//! disconnected boundary walks returns `None`; it never certifies an empty mask.

use std::collections::BTreeMap;

use cadcraft_geom::Vec2;

use crate::WorkBudget;

type Key = (u64, u64);
type Source = (Key, Key);

fn key(p: Vec2) -> Key {
    // Signed zero denotes the same geometric endpoint.
    (if p.x == 0.0 { 0 } else { p.x.to_bits() }, if p.y == 0.0 { 0 } else { p.y.to_bits() })
}

// Prove collinearity instead of inferring it from an interpolated, zero-width slab. The
// subtraction residual and fused-product residual reject rounding and underflow ambiguity.
fn difference(a: f64, b: f64) -> Option<f64> {
    let d = a - b;
    let bv = a - d;
    let av = d + bv;
    let error = (a - av) + (bv - b);
    (d.is_finite() && error == 0.0).then_some(d)
}

pub(crate) fn collinear(a: Vec2, b: Vec2, c: Vec2) -> Option<bool> {
    if a == c || b == c {
        return Some(true);
    }
    let delta = b - a;
    let offset = c - a;
    let (left, right) = (delta.x * offset.y, delta.y * offset.x);
    let determinant = left - right;
    let sum = left.abs() + right.abs();
    // The fast orientation error bound includes subtraction and product rounding. Clearly
    // different lines need no exact-zero proof; near cancellation takes the residual path.
    if determinant.is_finite()
        && sum.is_finite()
        && sum >= f64::MIN_POSITIVE / f64::EPSILON / f64::EPSILON
        && determinant.abs() > 8.0 * f64::EPSILON * sum
    {
        return Some(false);
    }
    let d = Vec2::new(difference(b.x, a.x)?, difference(b.y, a.y)?);
    let v = Vec2::new(difference(c.x, a.x)?, difference(c.y, a.y)?);
    let (p, q) = (d.x * v.y, d.y * v.x);
    // Keep the entire exact product within the floating-point exponent range. Below this
    // bound an equal rounded product and residual need not prove equal exact products.
    let floor = f64::MIN_POSITIVE / f64::EPSILON / f64::EPSILON;
    let usable = |product: f64, x: f64, y: f64| product.is_finite() && (x == 0.0 || y == 0.0 || product.abs() >= floor);
    if !usable(p, d.x, v.y) || !usable(q, d.y, v.x) {
        return None;
    }
    Some(p == q && d.x.mul_add(v.y, -p) == d.y.mul_add(v.x, -q))
}

pub(crate) fn same_line(left: (Vec2, Vec2), right: (Vec2, Vec2)) -> Option<bool> {
    Some(collinear(left.0, left.1, right.0)? && collinear(left.0, left.1, right.1)?)
}

pub(crate) fn no_area(outline: &[Vec2]) -> Option<bool> {
    let Some(&a) = outline.first() else {
        return Some(true);
    };
    let Some(&b) = outline.iter().find(|&&p| p != a) else {
        return Some(true);
    };
    let mut unknown = false;
    for &c in outline {
        match collinear(a, b, c) {
            Some(false) => return Some(false),
            None => unknown = true,
            Some(true) => {}
        }
    }
    if unknown { None } else { Some(true) }
}

#[derive(Clone, Copy)]
struct Edge {
    a: Vec2,
    b: Vec2,
    source: Option<Source>,
}

fn add(edges: &mut BTreeMap<(Key, Key), Edge>, edge: Edge, work: &mut WorkBudget) -> Option<()> {
    if edge.a == edge.b {
        return Some(());
    }
    if !work.spend(2 + 2 * usize::BITS.saturating_sub(edges.len().saturating_add(1).leading_zeros()) as usize) {
        return None;
    }
    let (a, b) = (key(edge.a), key(edge.b));
    let pair = if a < b { (a, b) } else { (b, a) };
    match edges.remove(&pair) {
        Some(was) if was.a == edge.b && was.b == edge.a => Some(()),
        Some(_) => None,
        None => {
            if !work.keep(edges.len().saturating_add(1).saturating_mul(2), 2) {
                return None;
            }
            edges.insert(pair, edge);
            Some(())
        }
    }
}

/// The single closed painted boundary of a raw image mask, without a closing duplicate.
/// `Some(empty)` proves no area (including a path the CPU mask rejects as non-finite).
/// `None` means unresolved within `work`, including disconnected boundaries.
/// The caller keeps the position lock and offers no invented edge on an unresolved mask.
pub fn image_clip_boundary(outline: &[Vec2], work: &mut WorkBudget) -> Option<Vec<Vec2>> {
    let slabs = crate::fill::image_slabs(outline, work)?;
    let mut edges = BTreeMap::new();
    let mut horizontal: Vec<(f64, f64, i32)> = Vec::new();
    for slab in slabs {
        let [a, b, c, d] = slab.corners;
        // A zero-width slab is a retraced path, never paint. Positive extents of the stored
        // path do not prove area; a slanted collinear triangle also has two positive extents.
        if a.x == b.x && c.x == d.x {
            continue;
        }
        let source = |(a, b)| Some((key(a), key(b)));
        add(&mut edges, Edge { a: b, b: c, source: source(slab.sides[1]) }, work)?;
        add(&mut edges, Edge { a: d, b: a, source: source(slab.sides[0]) }, work)?;
        for (p, q) in [(a, b), (c, d)] {
            if p.x == q.x {
                continue;
            }
            if !work.keep(horizontal.len().saturating_add(2), 2) {
                return None;
            }
            let sign = if p.x < q.x { 1 } else { -1 };
            horizontal.push((p.y, p.x.min(q.x), sign));
            horizontal.push((p.y, p.x.max(q.x), -sign));
        }
    }
    if !work.spend(crate::fill::sort_cost(horizontal.len())) {
        return None;
    }
    horizontal.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut previous: Option<(f64, f64)> = None;
    let mut winding: i32 = 0;
    for (y, x, change) in horizontal {
        if !work.spend(1) {
            return None;
        }
        if let Some((py, px)) = previous {
            if y == py && x != px && winding != 0 {
                if !matches!(winding, -1 | 1) {
                    return None;
                }
                let (a, b) = (Vec2::new(px, y), Vec2::new(x, y));
                let (a, b) = if winding > 0 { (a, b) } else { (b, a) };
                add(&mut edges, Edge { a, b, source: None }, work)?;
            } else if y != py && winding != 0 {
                return None;
            }
        }
        winding = winding.checked_add(change)?;
        previous = Some((y, x));
    }
    if winding != 0 {
        return None;
    }
    join(edges, outline, work)
}

fn join(edges: BTreeMap<(Key, Key), Edge>, outline: &[Vec2], work: &mut WorkBudget) -> Option<Vec<Vec2>> {
    if !work.spend(
        crate::fill::sort_cost(edges.len())
            .saturating_add(outline.len().saturating_mul(usize::BITS.saturating_sub(edges.len().leading_zeros()) as usize)),
    ) {
        return None;
    }
    let mut next: BTreeMap<Key, Vec<Edge>> = BTreeMap::new();
    let count = edges.len();
    for edge in edges.into_values() {
        next.entry(key(edge.a)).or_default().push(edge);
    }
    let Some(start) = outline.iter().map(|p| key(*p)).find(|p| next.contains_key(p)).or_else(|| next.keys().next().copied()) else {
        return Some(Vec::new());
    };
    let mut cursor = start;
    let mut pending: Vec<Edge> = Vec::new();
    let mut walk = Vec::new();
    // Follow connected crossings without recursion. Distinct rings cannot be certified as one
    // walk; a boundary connected at a crossing can, with each directed side visited once.
    let search_cost = 2 + usize::BITS.saturating_sub(next.len().leading_zeros()) as usize;
    loop {
        if !work.spend(search_cost) {
            return None;
        }
        if let Some(edge) = next.get_mut(&cursor).and_then(Vec::pop) {
            if !work.keep(pending.len().saturating_add(1).saturating_mul(2), 2) {
                return None;
            }
            cursor = key(edge.b);
            pending.push(edge);
        } else if let Some(edge) = pending.pop() {
            if !work.keep(walk.len().saturating_add(1).saturating_mul(2), 2) {
                return None;
            }
            cursor = key(edge.a);
            walk.push(edge);
        } else {
            break;
        }
    }
    if walk.len() != count || cursor != start {
        return None;
    }
    walk.reverse();
    let mut cursor = start;
    for edge in &walk {
        if !work.spend(1) || key(edge.a) != cursor {
            return None;
        }
        cursor = key(edge.b);
    }
    if cursor != start {
        return None;
    }
    let mut result = Vec::new();
    for (i, edge) in walk.iter().enumerate() {
        let previous = if i == 0 { walk.last()? } else { walk.get(i - 1)? };
        // Slab cuts inside one original straight side are not new stored vertices. Keep real
        // corners and intersections; join only sides whose original source is identical.
        let continuation = match (previous.source, edge.source) {
            (Some(a), Some(b)) => a == b,
            (None, None) => previous.a.y == edge.b.y,
            _ => false,
        };
        if !continuation {
            if !work.keep(result.len().saturating_add(1), 1) {
                return None;
            }
            result.push(edge.a);
        }
    }
    (result.len() >= 3).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boundary(points: &[(f64, f64)]) -> Result<Vec<Vec2>, &'static str> {
        let raw: Vec<Vec2> = points.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        image_clip_boundary(&raw, &mut WorkBudget::new(16_000_000, 65_536)).ok_or("a resolved mask")
    }

    #[test]
    fn collinear_and_unequally_split_retraced_paths_have_no_painted_side() -> Result<(), &'static str> {
        assert!(boundary(&[(1., 1.), (7., 3.), (4., 2.)])?.is_empty());
        assert!(boundary(&[(0., 0.), (49., 49.), (1., 1.)])?.is_empty());
        let triangle = boundary(&[(1., 1.), (3., 1.), (1., 3.), (1., 1.), (7., 3.), (4., 2.), (1., 1.)])?;
        assert_eq!(triangle.len(), 3);
        assert!(triangle.iter().all(|p| p.x <= 3. && p.y <= 3.));
        assert!(cadcraft_geom::point_in_polygon(&triangle, Vec2::new(1.5, 1.5)));
        assert!(!cadcraft_geom::point_in_polygon(&triangle, Vec2::new(5.5, 2.5)));
        Ok(())
    }

    #[test]
    fn overlapping_horizontal_sides_cancel_across_different_splits() -> Result<(), &'static str> {
        let ring = boundary(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.), (0., 0.), (2., 0.), (6., 0.), (2., 0.)])?;
        assert!(cadcraft_geom::point_in_polygon(&ring, Vec2::new(2., 2.)));
        assert!(!cadcraft_geom::point_in_polygon(&ring, Vec2::new(5., 1.)));
        assert!(ring.iter().all(|p| p.x <= 4.));
        Ok(())
    }

    #[test]
    fn nonfinite_raw_masks_are_rejected_whole_and_work_refusals_are_incomplete() -> Result<(), &'static str> {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(boundary(&[(0., 0.), (4., 0.), (bad, 2.), (4., 4.), (0., 4.)])?.is_empty());
        }
        let ring = [Vec2::ZERO, Vec2::new(4., 0.), Vec2::new(0., 4.)];
        for allowance in [0, 2, 8, 32] {
            let mut work = WorkBudget::new(allowance, 65_536);
            assert!(image_clip_boundary(&ring, &mut work).is_none());
            assert!(work.spent() > allowance, "the refusal precedes expensive work");
        }
        Ok(())
    }

    #[test]
    fn a_crossing_mask_keeps_both_painted_lobes_without_a_stored_path_spur() -> Result<(), &'static str> {
        let ring = boundary(&[(0., 0.), (4., 4.), (0., 4.), (4., 0.)])?;
        assert!(cadcraft_geom::point_in_polygon(&ring, Vec2::new(2., 0.5)));
        assert!(cadcraft_geom::point_in_polygon(&ring, Vec2::new(2., 3.5)));
        assert!(!cadcraft_geom::point_in_polygon(&ring, Vec2::new(0.5, 2.)));
        Ok(())
    }
}

#[cfg(test)]
mod mask_tests {
    use super::*;
    use cadcraft_doc::{Common, Drawing, EntityKind, Image, Raster, Space};
    use cadcraft_geom::Vec3;
    use std::sync::Arc;

    #[test]
    fn resolved_boundaries_agree_with_raw_cpu_masks_away_from_edges() -> Result<(), Box<dyn std::error::Error>> {
        let paths = [
            vec![(1., 1.), (7., 3.), (4., 2.)],
            vec![(1., 1.), (3., 1.), (1., 3.), (1., 1.), (7., 3.), (4., 2.), (1., 1.)],
            vec![(1., 1.), (7., 1.), (1., 3.), (1., 1.), (2., 1.2), (3., 1.4), (2., 1.2), (1., 1.)],
            vec![(1., 1.), (7., 3.), (1., 3.), (7., 1.)],
            vec![(1., 1.), (7., 1.), (7., 3.), (1., 3.), (1., 1.), (7., 1.), (7., 3.), (1., 3.)],
            vec![(1., 1.), (7., 1.), (f64::NAN, 2.), (7., 3.), (1., 3.)],
        ];
        let mut painted = 0;
        let mut empty = 0;
        for path in paths {
            let raw: Vec<Vec2> = path.into_iter().map(|(x, y)| Vec2::new(x, y)).collect();
            let Some(boundary) = image_clip_boundary(&raw, &mut WorkBudget::new(16_000_000, 65_536)) else {
                continue;
            };
            let mut drawing = Drawing::new_metric();
            drawing.header.set_i64("IMAGEFRAME", 0);
            drawing.rasters.insert("picture.png", Arc::new(Raster::new(2, 2, vec![255; 16]).ok_or("the synthetic raster is valid")?));
            let h = drawing.add(
                &Space::Model,
                Common::default(),
                EntityKind::Image(Image {
                    path: "picture.png".into(),
                    u: Vec3::new(1., 0., 0.),
                    v: Vec3::new(0., 1., 0.),
                    size: Vec2::new(8., 4.),
                    clipping: true,
                    clip: raw.iter().map(|p| Vec2::new(p.x - 0.5, 3.5 - p.y)).collect(),
                    ..Image::default()
                }),
            )?;
            let list = crate::build_entities(
                &drawing,
                std::iter::once(drawing.entity(h).ok_or("the image entity exists")?.as_ref()),
                &crate::Options::default(),
            );
            let pixel = |p| -> Result<u8, Box<dyn std::error::Error>> {
                let view = crate::raster::View { center: p, scale: 128., width: 8, height: 8 };
                Ok(crate::raster::render(&list, &view, &crate::raster::RasterOptions::default())
                    .ok_or("the synthetic render succeeds")?
                    .pixel(4, 4)
                    .ok_or("the sample pixel exists")?
                    .red())
            };
            let background = pixel(Vec2::new(20., 20.))?;
            for y in 0..8 {
                for x in 0..16 {
                    let p = Vec2::new(x as f64 * 0.5 + 0.173, y as f64 * 0.5 + 0.147);
                    let inside = |p| cadcraft_geom::point_in_polygon(&boundary, p);
                    // Samples well away from the boundary avoid comparing geometric membership
                    // with partial coverage of an antialiased edge pixel.
                    if [Vec2::new(-0.03, -0.03), Vec2::new(0.03, -0.03), Vec2::new(0.03, 0.03), Vec2::new(-0.03, 0.03)]
                        .iter()
                        .any(|delta| inside(p + *delta) != inside(p))
                    {
                        continue;
                    }
                    let drawn = pixel(p)? > background;
                    assert_eq!(drawn, inside(p), "raw={raw:?}, p={p:?}, boundary={boundary:?}");
                    if drawn {
                        painted += 1;
                    } else {
                        empty += 1;
                    }
                }
            }
        }
        assert!(painted > 20 && empty > 100, "the comparison reaches paint and background");
        Ok(())
    }
}

#[cfg(test)]
mod ordinary_hit_tests {
    use super::*;
    use cadcraft_doc::{Image, Raster};
    use cadcraft_geom::{Line, Mat3, Vec3};
    use std::sync::Arc;

    #[test]
    fn bounded_ordinary_image_hits_keep_the_same_degenerate_spur_and_refuse_partial_work() -> Result<(), Box<dyn std::error::Error>> {
        let raw = [(1., 1.), (3., 1.), (1., 3.), (1., 1.), (7., 3.), (4., 2.), (1., 1.)];
        let raster = Arc::new(Raster::new(2, 2, vec![255; 16]).ok_or("the synthetic raster is valid")?);
        let entity = Image {
            u: Vec3::new(1., 0., 0.),
            v: Vec3::new(0., 1., 0.),
            size: Vec2::new(8., 4.),
            clipping: true,
            clip: raw.iter().map(|&(x, y)| Vec2::new(x - 0.5, 3.5 - y)).collect(),
            ..Image::default()
        };
        let image = crate::placed_image(&entity, &Mat3::IDENTITY, &raster);
        let [a, b, c, d] = image.corners();
        let mut tris = vec![a, b, c, a, c, d];
        for outline in &image.clips {
            tris = crate::clip::PolyClip::new(outline).ok_or("the finite clip resolves")?.clip_triangles(&tris);
        }
        let point = Vec2::new(5.5, 2.5);
        let expected = tris
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[a, b, c]| [(a, b), (b, c), (c, a)])
            .map(|(a, b)| Line::new(a, b).dist(point))
            .fold(f64::INFINITY, f64::min);
        let mut work = WorkBudget::new(16_000_000, 65_536);
        assert_eq!(crate::clip::image_hit_distance_bounded(&image, point, [], &mut work), Some(expected));
        assert!(expected < 0.01, "the ordinary selector really reaches the unpainted spur");
        let mut work = WorkBudget::new(8, 4);
        assert!(crate::clip::image_hit_distance_bounded(&image, point, [], &mut work).is_none());
        Ok(())
    }
}
