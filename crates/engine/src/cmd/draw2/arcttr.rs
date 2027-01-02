//! ARC tangent, tangent, radius: an arc from one object to another, tangent to both.
//!
//! The arc is the part of a tangent circle between its two tangent points. A point says which
//! arc is meant: given in place of the radius, the arc runs through it; given after a typed
//! radius, the arc of that radius passing nearest to it is taken.

use super::tancircle::{pick_pair, picks_are_current, tan_obj};
use super::{
    Accept, Arc, Circle, EntityKind, Input, Interactive, Prompt, Result, Session, Step, TanObj, Value, Vec2, added, arc, bad, curves, number, other,
    point_value, raised, size_param,
};
use cadcraft_doc::Entity;
use cadcraft_geom::{EPS, Vec3};

/// An object and the point it was picked at.
type Pick = (TanObj, Vec2);

const NO_ARC_RADIUS: &str = "No arc of that radius touches both objects.";
const NO_ARC_POINT: &str = "No arc through that point touches both objects.";

/// The two arcs of `c` between its tangent points with `a` and `b`. `None` when the two objects
/// are touched at one point, which leaves no arc.
fn parts(a: Pick, b: Pick, c: Circle) -> Option<[Arc; 2]> {
    if !(c.center.is_finite() && c.radius.is_finite()) {
        return None;
    }
    let (t1, t2) = (a.0.touch(&c), b.0.touch(&c));
    // Rounding parts the two tangent points where the objects touch each other. Such an arc is no
    // higher over its chord than rounding, while its length can be far more.
    let height = 256.0 * f64::EPSILON * c.center.x.abs().max(c.center.y.abs()).max(c.radius);
    if t1.dist(t2) <= (8.0 * c.radius).sqrt() * height.sqrt() {
        return None;
    }
    let (a1, a2) = (c.center.angle_to(t1), c.center.angle_to(t2));
    Some([Arc::new(c.center, c.radius, a1, a2), Arc::new(c.center, c.radius, a2, a1)])
}

/// How far the tangent points of `c` lie from the picks.
fn from_picks(a: Pick, b: Pick, c: &Circle) -> f64 {
    a.0.touch(c).dist(a.1) + b.0.touch(c).dist(b.1)
}

/// Whether `c` goes around the circle `o`, holding it inside. `None` for a line.
fn goes_around(o: &TanObj, c: &Circle) -> Option<bool> {
    match o {
        TanObj::Line(_) => None,
        TanObj::Circle(k) => {
            // Touching from inside, the centres are `r - R` apart; from outside, `r + R`.
            let apart = c.center.dist(k.center);
            Some(c.radius > k.radius && (apart - (c.radius - k.radius)).abs() < (apart - (c.radius + k.radius)).abs())
        }
    }
}

/// Whether `c` goes around one of two circles and not the other.
fn mixed(a: &TanObj, b: &TanObj, c: &Circle) -> bool {
    matches!((goes_around(a, c), goes_around(b, c)), (Some(x), Some(y)) if x != y)
}

/// The circles through `q` tangent to both objects. Inverting about `q` turns each of them into a
/// straight line tangent to the images of the two objects, which solves them exactly.
fn circles_through(a: &TanObj, b: &TanObj, q: Vec2) -> Vec<Circle> {
    // A smaller circle is only rounding, as at a point where the two objects cross.
    let smallest = EPS.max(64.0 * f64::EPSILON * q.x.abs().max(q.y.abs()));
    // Normalize the inversion using the geometry relative to q. A line's endpoints set its
    // direction, and the distance from q to the infinite line sets its scale.
    let measure = |o: &TanObj| match o {
        TanObj::Line(l) => {
            let gap = l.dir().perp().dot(q - l.a).abs();
            (gap, gap <= smallest)
        }
        TanObj::Circle(k) => {
            let d = q.dist(k.center);
            let scale = d.max(k.radius);
            let tolerance = smallest.max(64.0 * f64::EPSILON * scale);
            (scale, (d - k.radius).abs() <= tolerance)
        }
    };
    let ((sa, on_a), (sb, on_b)) = (measure(a), measure(b));
    let s = sa.max(sb);
    // Where the two objects cross, no circle but a point touches both.
    if !(s.is_finite() && s > 0.0) || (on_a && on_b) {
        return Vec::new();
    }
    // A point on one of the objects has no image for it: the circles there touch that object at
    // the point itself.
    for (on, touches, to) in [(a, on_a, b), (b, on_b, a)] {
        if touches {
            let normal = match on {
                TanObj::Line(l) => l.dir().perp(),
                TanObj::Circle(k) => (q - k.center).normalized(),
            };
            return keep_tangent(a, b, touching_at(q, normal, to), smallest);
        }
    }
    // Inversion about `q` turns a circle sought into a line n·x = k, |n| = 1, in units of `s`, and
    // each object asks that n·v - p·k = ±c. For a line, v is its normal, p twice its signed distance
    // from `q` and c one; for a circle, v is its centre, p the power of `q` and c its radius.
    // Nothing is divided by p, so a point close to an object loses no precision.
    let equation = |o: &TanObj| -> (Vec3, f64) {
        match o {
            TanObj::Line(l) => {
                let n = (l.b - l.a).normalized().perp();
                (n.to3(-2.0 * n.dot(l.a - q) / s), 1.0)
            }
            TanObj::Circle(k) => {
                let v = (k.center - q) / s;
                let (d, r) = (v.len(), k.radius / s);
                (v.to3((r - d) * (d + r)), r)
            }
        }
    };
    let ((e1, r1), (e2, r2)) = (equation(a), equation(b));
    // The (n, k) that meet both equations are x + along·t.
    let along = e1.cross(e2);
    let len2 = along.xy().len2();
    if !(len2.is_finite() && len2 > 0.0) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for side in [1.0, -1.0] {
        let x = (e2.cross(along) * r1 + along.cross(e1) * (side * r2)) * (1.0 / along.dot(along));
        // |n| = 1 is a quadratic in t; this is a quarter of its discriminant.
        let disc = len2 - x.xy().cross(along.xy()).powi(2);
        if disc.is_nan() || disc < -2e-12 * len2 {
            continue;
        }
        let root = disc.max(0.0).sqrt();
        for turn in [1.0, -1.0] {
            let t = (root * turn - x.xy().dot(along.xy())) / len2;
            let n = x.xy() + along.xy() * t;
            let k = x.z + along.z * t;
            // A line through the origin inverts to a straight line, not a circle.
            if k.abs() < 1e-12 {
                continue;
            }
            found.push(Circle::new(q + n * (s / (2.0 * k)), s / (2.0 * k.abs())));
        }
    }
    keep_tangent(a, b, found, smallest)
}

/// The circles through `q` with their centres on `q + normal` (so touching there the object that
/// `normal` is square to) that also touch `other`.
fn touching_at(q: Vec2, normal: Vec2, other: &TanObj) -> Vec<Circle> {
    // The signed distance `t` from `q` to the centre: two solutions.
    let at = |t: f64| Circle::new(q + normal * t, t.abs());
    match other {
        TanObj::Line(l) => {
            let n = (l.b - l.a).normalized().perp();
            let h = n.dot(q - l.a);
            [1.0, -1.0].into_iter().map(|e| at(h / (e - n.dot(normal)))).collect()
        }
        TanObj::Circle(k) => {
            let v = q - k.center;
            let power = (k.radius - v.len()) * (k.radius + v.len());
            [1.0, -1.0].into_iter().map(|e| at(power / (2.0 * (normal.dot(v) + e * k.radius)))).collect()
        }
    }
}

/// Whether `c` is the picked circle `o` itself, to within rounding at their coordinates. It has no
/// tangent point there, and none of its arcs leaves the object.
fn coincides(o: &TanObj, c: &Circle) -> bool {
    let TanObj::Circle(k) = o else { return false };
    let scale = [k.center.x, k.center.y, c.center.x, c.center.y, k.radius, c.radius].into_iter().fold(0.0, |s: f64, v| s.max(v.abs()));
    let tolerance = 256.0 * f64::EPSILON * scale;
    k.center.near(c.center, tolerance) && (k.radius - c.radius).abs() <= tolerance
}

/// The finite circles of `found` larger than `smallest` that touch both objects, each once, and
/// are neither of the objects.
fn keep_tangent(a: &TanObj, b: &TanObj, found: Vec<Circle>, smallest: f64) -> Vec<Circle> {
    let mut out: Vec<Circle> = Vec::new();
    for c in found {
        if !(c.center.is_finite() && c.radius.is_finite()) || coincides(a, &c) || coincides(b, &c) {
            continue;
        }
        let touches = |o: &TanObj| (o.touch(&c).dist(c.center) - c.radius).abs() <= 1e-6 * c.radius.max(1.0);
        if c.radius > smallest && touches(a) && touches(b) && !out.iter().any(|x| x.center.near(c.center, 1e-9 * c.radius)) {
            out.push(c);
        }
    }
    out
}

/// The arc through `q` tangent to both objects. Of several, one that does not go around just one
/// of two circles comes first, then the one turning through the smallest angle, then the one
/// nearest the picks.
fn arc_through(a: Pick, b: Pick, q: Vec2) -> Option<Arc> {
    circles_through(&a.0, &b.0, q)
        .into_iter()
        .flat_map(|c| {
            let (odd, score) = (mixed(&a.0, &b.0, &c), from_picks(a, b, &c));
            // Where `q` is a tangent point, both parts of the circle run through it.
            let near = 1e-7 * c.radius;
            parts(a, b, c).into_iter().flatten().filter(move |x| x.closest(q).dist(q) <= near).map(move |x| (odd, x, score))
        })
        .min_by(|x, y| {
            let turn = if (x.1.sweep() - y.1.sweep()).abs() > 1e-9 { x.1.sweep().total_cmp(&y.1.sweep()) } else { std::cmp::Ordering::Equal };
            x.0.cmp(&y.0).then(turn).then(x.2.total_cmp(&y.2))
        })
        .map(|x| x.1)
}

/// Tangent circles of radius `r` for parallel lines or concentric circles. The picks locate each
/// candidate along the lines or around the common center. `None` for other objects, and for
/// circles that no such candidate touches, which the general solver may still tell apart.
fn between(a: Pick, b: Pick, r: f64) -> Option<Vec<Circle>> {
    let m = a.1.lerp(b.1, 0.5);
    // How far rounding moves a point of the drawing.
    let rounding = |p: &[Vec2]| p.iter().fold(0.0, |s: f64, q| s.max(q.x.abs()).max(q.y.abs())) * 8.0 * f64::EPSILON;
    // The radius must fill the gap to within what rounding of the source coordinates and of the
    // projections onto them can move a tangent point: a resolvable mismatch leaves an arc short of
    // the objects and is refused, whatever fraction of the radius it is.
    let extent = |o: &TanObj| match o {
        TanObj::Line(l) => l.a.x.abs().max(l.a.y.abs()).max(l.b.x.abs()).max(l.b.y.abs()),
        TanObj::Circle(k) => k.center.x.abs().max(k.center.y.abs()).max(k.radius),
    };
    let scale = [extent(&a.0), extent(&b.0), r, a.1.x.abs(), a.1.y.abs(), b.1.x.abs(), b.1.y.abs()].into_iter().fold(0.0, f64::max);
    let fit = 16.0 * f64::EPSILON * scale;
    let tangent_at = |center| {
        let c = Circle::new(center, r);
        let touches = |o: &TanObj| (o.touch(&c).dist(center) - r).abs() <= fit;
        (touches(&a.0) && touches(&b.0)).then_some(c)
    };
    match (a.0, b.0) {
        (TanObj::Line(l), TanObj::Line(k)) => {
            let turned = (l.b - l.a).normalized().cross((k.b - k.a).normalized()).abs();
            // Each line turns as far as its own ends are rounded: a short one more than a long one.
            let bound = rounding(&[l.a, l.b]) / l.len() + rounding(&[k.a, k.b]) / k.len();
            if turned > bound.max(1e-9) {
                return None;
            }
            let center = l.project(m).lerp(k.project(m), 0.5);
            Some(tangent_at(center).into_iter().collect())
        }
        (TanObj::Circle(x), TanObj::Circle(y)) => {
            // An edit leaves a center off by rounding at the size of the figure, which near the
            // origin is far more than rounding at the center's own coordinates.
            let size = [x.center.x, x.center.y, y.center.x, y.center.y, x.radius, y.radius].into_iter().fold(0.0, |s: f64, v| s.max(v.abs()));
            let off = 64.0 * f64::EPSILON * size;
            if !x.center.near(y.center, off) {
                return None;
            }
            // A vector no longer than rounding points nowhere.
            let direction =
                |toward: Vec2, fallback: Vec2| [toward, fallback].into_iter().find(|v| v.len() > off.max(EPS)).map_or(Vec2::X, Vec2::normalized);
            // Across the gap, the tangencies are on the same side of the common center. The
            // enclosing arc touches the inner circle opposite the outer one.
            let (inner, outer) = if x.radius <= y.radius { (a.1, b.1) } else { (b.1, a.1) };
            let across_gap = direction(m - x.center, a.1 - x.center);
            let around_inner = direction(outer - inner, outer - x.center);
            let mean = x.radius / 2.0 + y.radius / 2.0;
            let half_gap = (x.radius - y.radius).abs() / 2.0;
            let found: Vec<Circle> = [x.center + across_gap * mean, x.center + around_inner * half_gap].into_iter().filter_map(tangent_at).collect();
            // A radius that fills no gap is left to the general solver: a center offset below
            // the bound above may still be one that it can resolve.
            (!found.is_empty()).then_some(found)
        }
        _ => None,
    }
}

/// The circles of radius `r` tangent to both objects. Parallel lines are left to `between`: where
/// rounding makes them cross, `circles_of_radius` finds circles very far away. Circles taken for
/// concentric go to `circles_of_radius` when their gap is not the radius asked for. A circle that
/// is one of the picked circles itself is left out: it has no tangent point there.
fn circles_of(a: Pick, b: Pick, r: f64) -> Vec<Circle> {
    let mut found = between(a, b, r).unwrap_or_else(|| curves::circles_of_radius(a.0, b.0, r));
    found.retain(|c| !coincides(&a.0, c) && !coincides(&b.0, c));
    found
}

/// The arc of radius `r` tangent to both objects passing nearest to `side`, both parts of every
/// tangent circle of that radius being arcs to choose from.
fn arc_beside(a: Pick, b: Pick, r: f64, side: Vec2) -> Option<Arc> {
    circles_of(a, b, r)
        .into_iter()
        .flat_map(|c| {
            let score = from_picks(a, b, &c);
            parts(a, b, c).into_iter().flatten().map(move |x| (x, score))
        })
        .min_by(|x, y| {
            let (dx, dy) = (x.0.closest(side).dist(side), y.0.closest(side).dist(side));
            let near = if (dx - dy).abs() > 1e-9 * r { dx.total_cmp(&dy) } else { std::cmp::Ordering::Equal };
            near.then(x.1.total_cmp(&y.1)).then(x.0.sweep().total_cmp(&y.0.sweep()))
        })
        .map(|x| x.0)
}

/// The arc of radius `r` when no point says which: the shorter arc of the circle nearest the
/// picks, chosen as `circle.ttr` does among those that leave an arc.
fn arc_by_picks(a: Pick, b: Pick, r: f64) -> Option<Arc> {
    let [one, other] =
        circles_of(a, b, r).into_iter().filter_map(|c| Some((parts(a, b, c)?, from_picks(a, b, &c)))).min_by(|x, y| x.1.total_cmp(&y.1))?.0;
    // Two half circles are equally long but for rounding.
    Some(if one.sweep() <= other.sweep() + 1e-9 { one } else { other })
}

/// `p[key]` as a point: `None` when absent, an error when it is something else.
fn optional_point(p: &Value, key: &str) -> Result<Option<Vec2>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => point_value(v).map(Some).ok_or_else(|| bad("arc.ttr", format!("`{key}` must be a point [x, y]"))),
    }
}

pub(super) fn run_arc_ttr(s: &mut Session, p: &Value) -> Result<Value> {
    let (h1, p1) = pick_pair("arc.ttr", p, "h1", "p1")?;
    let (h2, p2) = pick_pair("arc.ttr", p, "h2", "p2")?;
    let radius = size_param("arc.ttr", p, "radius", false)?;
    let side = optional_point(p, "side")?;
    let through = optional_point(p, "through")?;
    let a = (tan_obj(s, h1, p1)?, p1);
    let b = (tan_obj(s, h2, p2)?, p2);
    let found = match (radius, through) {
        (Some(r), None) => match side {
            Some(q) => arc_beside(a, b, r, q),
            None => arc_by_picks(a, b, r),
        }
        .ok_or_else(|| other(NO_ARC_RADIUS))?,
        (None, Some(q)) if side.is_none() => arc_through(a, b, q).ok_or_else(|| other(NO_ARC_POINT))?,
        _ => return Err(bad("arc.ttr", "give `radius` (with an optional `side`) or `through`")),
    };
    added(s.add_entity(arc(&found))?)
}

/// The prompts: two objects, then the radius or a point on the arc; a typed radius is followed by
/// a point on the side of the arc.
#[derive(Default)]
pub(crate) struct ArcTtrM {
    picks: Vec<(std::sync::Arc<Entity>, Pick)>,
    radius: Option<f64>,
    /// The Z of the first pick, which the arc lies at.
    z: f64,
}

impl ArcTtrM {
    fn pair(&self) -> Option<(Pick, Pick)> {
        Some((self.picks.first()?.1, self.picks.get(1)?.1))
    }

    fn picks_are_current(&self, s: &Session) -> bool {
        picks_are_current(s, &self.picks)
    }

    /// The arc the point `q` stands for: previewed at the cursor and drawn on a click.
    fn arc_at(&self, q: Vec2) -> Option<Arc> {
        let (a, b) = self.pair()?;
        match self.radius {
            Some(r) => arc_beside(a, b, r, q),
            None => arc_through(a, b, q),
        }
    }

    fn draw(&self, s: &mut Session, found: &Arc) -> Result<Step> {
        s.add_entity(raised(arc(found), self.z))?;
        Ok(Step::Done)
    }
}

impl Interactive for ArcTtrM {
    fn name(&self) -> &'static str {
        "ARC"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match (self.picks.len(), self.radius) {
            (0, _) => Prompt::new("Specify point on object for first tangent of arc", Accept::POINT),
            (1, _) => Prompt::new("Specify point on object for second tangent of arc", Accept::POINT),
            (_, None) => Prompt::new("Specify radius of arc or a point on it", Accept::POINT_OR_NUMBER),
            (_, Some(_)) => Prompt::new("Specify point on the side of the arc, or press Enter for the shorter one", Accept::POINT),
        }
    }
    fn holds_point(&self) -> bool {
        !self.picks.is_empty()
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(i, Input::Enter) && self.radius.is_none() {
            return Ok(Step::Cancel);
        }
        if !self.picks.is_empty() && !self.picks_are_current(s) {
            *self = Self::default();
            s.refuse("A tangent object changed. Select the objects again.");
            return Ok(Step::Continue);
        }
        if self.picks.len() < 2 {
            return match i {
                Input::Point(p) => {
                    let source = curves::pick_at(s, p).and_then(|h| s.try_doc()?.entity(h)).cloned().ok_or_else(|| other("*Invalid selection*"))?;
                    let o = tan_obj(s, source.handle, p)?;
                    if self.picks.first().is_some_and(|(_, (target, _))| *target == o) {
                        return Err(other("Select a different object."));
                    }
                    if self.picks.is_empty() {
                        self.z = s.point_z();
                    }
                    self.picks.push((source, (o, p)));
                    Ok(Step::Continue)
                }
                _ => Err(other("Select an object.")),
            };
        }
        let Some((a, b)) = self.pair() else { return Ok(Step::Cancel) };
        match (i, self.radius) {
            (Input::Point(q), r) => {
                let found = self.arc_at(q).ok_or_else(|| other(if r.is_some() { NO_ARC_RADIUS } else { NO_ARC_POINT }))?;
                self.draw(s, &found)
            }
            (Input::Text(t), None) => {
                let r = number(&t).ok_or_else(|| other("Requires numeric distance or a point."))?;
                if r.is_nan() || r <= 0.0 {
                    return Err(other("Value must be positive and nonzero."));
                }
                if arc_beside(a, b, r, a.1).is_none() {
                    return Err(other(NO_ARC_RADIUS));
                }
                self.radius = Some(r);
                Ok(Step::Continue)
            }
            (Input::Enter, Some(r)) => match arc_by_picks(a, b, r) {
                Some(found) => self.draw(s, &found),
                None => Err(other(NO_ARC_RADIUS)),
            },
            _ => Err(other("Point required.")),
        }
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        if self.picks.len() < 2 || !self.picks_are_current(s) {
            return Vec::new();
        }
        self.arc_at(c).map(|a| vec![raised(arc(&a), self.z)]).unwrap_or_default()
    }
}
