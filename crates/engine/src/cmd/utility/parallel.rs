//! Tools > Inquiry > Check Parallel: whether two lines (or straight polyline segments) are
//! parallel, how far from it they are, and how far apart they lie.

use cadcraft_doc::{EntityKind, Handle};
use cadcraft_geom::{Segment, Vec2};
use serde_json::{Value, json};

use super::echo_message;
use crate::cmd::curves::{handle_param, pick_at};
use crate::cmd::{bad, point_param, points_param};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

const CMD: &str = "parallel.check";

pub(super) const PARAMS: &str = "{h1, h2, p1?, p2? (a point on each object: picks the polyline segment, required for a polyline)} | \
     {a: [[x,y],[x,y]], b: [[x,y],[x,y]]}, tolerance? (drawing units; default 1e-12 × the larger of: the first line's largest coordinate × the second line's length / the first line's length, and the second line's largest coordinate; each largest coordinate at least 1) → \
     {parallel, exact (the offset is exactly 0), angle (degrees, 0 to 90), offset (how far the second line moves sideways \
     from the first over its own length), length (of the second line), distanceStart, distanceEnd (from the first line, \
     extended, to the second line's ends), tolerance, message}; measured in plan (XY)";

/// How far two segments are from parallel.
struct Report {
    /// The angle between them, in degrees from 0 to 90.
    angle: f64,
    /// How far the second segment moves sideways from the first over its own length.
    offset: f64,
    /// The second segment's length.
    length: f64,
    /// The distance from the first segment's line to the second segment's start and end.
    start: f64,
    end: f64,
    /// An offset up to this counts as parallel.
    tolerance: f64,
}

impl Report {
    fn parallel(&self) -> bool {
        self.offset <= self.tolerance
    }

    /// Two lines: the measurements, then the answer in capitals, last, so it sits next to the
    /// prompt where the command line always shows it.
    fn message(&self) -> String {
        let verdict = if self.offset == 0.0 {
            "PARALLEL: exactly".to_string()
        } else if self.parallel() {
            format!("PARALLEL: off by {}, within the tolerance of {}", fine(self.offset), fine(self.tolerance))
        } else {
            format!("NOT PARALLEL: off by {} over {}", fine(self.offset), fine(self.length))
        };
        format!(
            "Angle = {}°, distance from the first line = {} at the start and {} at the end of the second line\n{verdict}",
            fine(self.angle),
            fine(self.start),
            fine(self.end),
        )
    }

    fn json(&self) -> Value {
        json!({
            "parallel": self.parallel(),
            "exact": self.offset == 0.0,
            "angle": self.angle,
            "offset": self.offset,
            "length": self.length,
            "distanceStart": self.start,
            "distanceEnd": self.end,
            "tolerance": self.tolerance,
            "message": self.message(),
        })
    }
}

/// A number with enough digits to show a deviation the drawing's own precision would round away:
/// up to eight decimals, or scientific notation below a millionth.
fn fine(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if v.abs() >= 1e-6 {
        let t = format!("{v:.8}");
        return t.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    format!("{v:.4e}")
}

/// |`u` × `w`| / `lu`, `lu` being `u`'s length: how far `w` reaches sideways from `u`'s direction.
/// The plain products keep an exact 0 for proportional directions and every offset they can hold;
/// only when one of them overflows, or underflows from two nonzero factors, it is measured again
/// from scaled vectors, which can't overflow on the way.
fn sideways(u: Vec2, w: Vec2, lu: f64) -> f64 {
    let lost = |a: f64, b: f64| {
        let t = a * b;
        !t.is_finite() || (a != 0.0 && b != 0.0 && t.abs() < f64::MIN_POSITIVE)
    };
    if !lost(u.x, w.y) && !lost(u.y, w.x) {
        let c = u.x * w.y - u.y * w.x;
        if c.is_finite() {
            return c.abs() / lu;
        }
    }
    let sw = w.x.abs().max(w.y.abs());
    if sw == 0.0 {
        return 0.0;
    }
    (u / lu).cross(w / sw).abs() * sw
}

/// The angle between `u` and `w` in degrees, 0 to 90, from both directions scaled to their
/// largest component, so neither line's length (however tiny or huge) rounds it away; exactly 0
/// when `offset` is exactly 0.
fn angle(u: Vec2, w: Vec2, offset: f64) -> f64 {
    if offset == 0.0 {
        return 0.0;
    }
    let unit = |v: Vec2| v / v.x.abs().max(v.y.abs());
    let (du, dw) = (unit(u), unit(w));
    du.cross(dw).abs().atan2(du.dot(dw).abs()).to_degrees()
}

/// `k` × `num` / `den`, in whichever order keeps every step in f64's range, so it is infinite
/// only when the result itself is.
fn scaled(k: f64, num: f64, den: f64) -> f64 {
    [k * (num / den), k / den * num, k * num / den].into_iter().find(|v| v.is_finite()).unwrap_or(f64::INFINITY)
}

/// Compare segment `b` with segment `a`; `None` when either has no length, or a line, the gap
/// between them, a distance or the default tolerance is too large to hold.
fn compare((a1, a2): (Vec2, Vec2), (b1, b2): (Vec2, Vec2), tolerance: Option<f64>) -> Option<Report> {
    let (u, v) = (a2 - a1, b2 - b1);
    let (l1, l2) = (u.len(), v.len());
    if !(l1 > 0.0 && l2 > 0.0 && l1.is_finite() && l2.is_finite()) {
        return None;
    }
    let (ds, de) = (b1 - a1, b2 - a1);
    if !(ds.is_finite() && de.is_finite()) {
        return None;
    }
    let offset = sideways(u, v, l1);
    // The rounding of the coordinates themselves: two lines drawn parallel far from the origin
    // differ by this much without anyone having moved them. The first line's direction is only as
    // exact as its ends, and that error grows over the second line's length; the second line's
    // ends add their own. The small factor goes first, and the length ratio is taken in an order
    // that overflows only when the result itself would.
    let size = |p: Vec2, q: Vec2| [p.x.abs(), p.y.abs(), q.x.abs(), q.y.abs()].into_iter().fold(1.0, f64::max);
    let noise = scaled(1e-12 * size(a1, a2), l2, l1).max(1e-12 * size(b1, b2));
    let r = Report {
        angle: angle(u, v, offset),
        offset,
        length: l2,
        start: sideways(u, ds, l1),
        end: sideways(u, de, l1),
        tolerance: tolerance.filter(|t| t.is_finite() && *t >= 0.0).unwrap_or(noise),
    };
    // A length ratio or a distance past f64's range is refused rather than reported as infinite.
    [r.offset, r.start, r.end, r.tolerance].iter().all(|v| v.is_finite()).then_some(r)
}

/// The straight piece of `h`: a line, or the polyline line segment nearest `at`. A polyline needs
/// `at`; an arc segment, or any other object, has none.
fn straight(s: &Session, h: Handle, at: Option<Vec2>) -> Option<(Vec2, Vec2)> {
    let at = match (&s.doc().ok()?.entity(h)?.kind, at) {
        (EntityKind::Line(l), None) => l.a.xy(),
        (_, Some(p)) => p,
        (_, None) => return None,
    };
    match crate::cmd::annotate::segment_at(s, h, at)? {
        Segment::Line(l) => Some((l.a, l.b)),
        _ => None,
    }
}

pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let pair = |key: &str| -> Result<Option<(Vec2, Vec2)>> {
        match points_param(p, key) {
            None => Ok(None),
            Some(pts) => match pts.as_slice() {
                [a, b] => Ok(Some((*a, *b))),
                _ => Err(bad(CMD, format!("`{key}` needs two points"))),
            },
        }
    };
    let (a, b) = match (pair("a")?, pair("b")?) {
        (Some(a), Some(b)) => (a, b),
        _ => {
            let seg = |hk: &str, pk: &str| -> Result<(Vec2, Vec2)> {
                let h = handle_param(p, hk).ok_or_else(|| bad(CMD, "give {a, b} or {h1, h2}"))?;
                straight(s, h, point_param(p, pk))
                    .ok_or_else(|| bad(CMD, format!("`{hk}` is not a line, or `{pk}` is not on a straight polyline segment")))
            };
            (seg("h1", "p1")?, seg("h2", "p2")?)
        }
    };
    // Missing or null is the default; anything else must be a number, so a typo such as "0" is
    // refused rather than quietly measured against the default.
    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => None,
        Some(t) => Some(t.as_f64().filter(|t| t.is_finite() && *t >= 0.0).ok_or_else(|| bad(CMD, "`tolerance` must be a number, 0 or more"))?),
    };
    Ok(compare(a, b, tolerance).ok_or_else(|| bad(CMD, "a line has no length, or the lines are too large to measure"))?.json())
}

/// Pick two lines or straight polyline segments, then report how parallel they are.
#[derive(Default)]
pub(super) struct ParallelM {
    first: Option<(Vec2, Vec2)>,
}

impl Interactive for ParallelM {
    fn holds_point(&self) -> bool {
        self.first.is_some()
    }
    fn name(&self) -> &'static str {
        "PARALLEL"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.first {
            None => Prompt::new("Select first line", Accept::POINT),
            Some(_) => Prompt::new("Select second line", Accept::POINT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let p = match i {
            Input::Point(p) => p,
            Input::Enter | Input::Cancel => {
                s.set_selection(Vec::new());
                return Ok(Step::Cancel);
            }
            _ => return Ok(Step::Continue),
        };
        let Some(h) = pick_at(s, p) else {
            s.echo("*Invalid selection*");
            return Ok(Step::Continue);
        };
        let Some(seg) = straight(s, h, Some(p)) else {
            s.echo("Select a line or a straight polyline segment.");
            return Ok(Step::Continue);
        };
        let Some(first) = self.first else {
            self.first = Some(seg);
            s.set_selection(vec![h]);
            return Ok(Step::Continue);
        };
        s.set_selection(Vec::new());
        match compare(first, seg, None) {
            Some(r) => echo_message(s, &json!({ "message": r.message() })),
            None => s.echo("A line has no length, or the lines are too large to measure."),
        }
        Ok(Step::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(a: (f64, f64), b: (f64, f64)) -> (Vec2, Vec2) {
        (Vec2::new(a.0, a.1), Vec2::new(b.0, b.1))
    }

    #[test]
    fn far_from_the_origin_rounding_is_not_a_deviation_but_a_hundredth_of_a_millimetre_is() {
        // Two lines 800 apart at the same bearing, at survey coordinates (UTM, millimetres).
        let o = Vec2::new(574_123_456.7, 6_234_567_891.2);
        let dir = Vec2::from_angle(0.7123);
        let side = dir.perp() * 800.0;
        let a = (o, o + dir * 12_345.678);
        let b = (o + side, o + side + dir * 12_345.678);
        let r = compare(a, b, None).unwrap();
        assert!(r.parallel(), "offset {} over tolerance {}", r.offset, r.tolerance);
        // Turned by 0.01 over its length: past the rounding.
        let skew = (b.0, b.1 + dir.perp() * 0.01);
        let r = compare(a, skew, None).unwrap();
        assert!(!r.parallel(), "offset {} under tolerance {}", r.offset, r.tolerance);
    }

    #[test]
    fn direction_does_not_matter_and_the_offset_grows_with_the_turn() {
        let a = seg((0.0, 0.0), (10_000.0, 0.0));
        let fwd = compare(a, seg((0.0, 500.0), (10_000.0, 500.0)), None).unwrap();
        let back = compare(a, seg((10_000.0, 500.0), (0.0, 500.0)), None).unwrap();
        assert!(fwd.parallel() && back.parallel());
        let small = compare(a, seg((0.0, 500.0), (10_000.0, 500.001)), None).unwrap();
        let large = compare(a, seg((0.0, 500.0), (10_000.0, 501.0)), None).unwrap();
        assert!(!small.parallel());
        assert!(large.offset > small.offset && large.angle > small.angle);
        assert!(small.end > small.start);
        // A tolerance the user gives accepts the small turn.
        assert!(compare(a, seg((0.0, 500.0), (10_000.0, 500.001)), Some(0.01)).unwrap().parallel());
    }

    #[test]
    fn tiny_and_huge_lines_are_measured_without_underflow_or_overflow() {
        // Perpendicular lines 1e-200 long: the raw cross product (1e-400) would underflow to 0.
        let r = compare(seg((0.0, 0.0), (1e-200, 0.0)), seg((0.0, 0.0), (0.0, 1e-200)), Some(0.0)).unwrap();
        assert!(!r.parallel() && r.offset > 0.0, "offset {}", r.offset);
        assert!((r.angle - 90.0).abs() < 1e-9, "angle {}", r.angle);
        // Collinear diagonals near 1e155: the raw cross product (1e310) would overflow.
        let r = compare(seg((0.0, 0.0), (1e155, 1e155)), seg((1e155, 1e155), (2e155, 2e155)), None).unwrap();
        assert!(r.parallel() && r.offset.is_finite(), "offset {} over tolerance {}", r.offset, r.tolerance);
        // Ends too far apart for their difference to hold: refused, not reported as infinite.
        assert!(compare(seg((-1.7e308, 0.0), (-1.6e308, 0.0)), seg((1.6e308, 1.0), (1.7e308, 1.0)), None).is_none());
        // A diagonal first line and ends whose distance to it (about 2.4e308) is past f64's range.
        assert!(compare(seg((0.0, 0.0), (1.0, 1.0)), seg((1.7e308, -1.7e308), (1.7e308, -1.6e308)), None).is_none());
        // A length ratio of 1e400 would make the default tolerance infinite and call any pair parallel.
        assert!(compare(seg((0.0, 0.0), (1e-200, 0.0)), seg((0.0, 0.0), (0.0, 1e200)), None).is_none());
        // With a tolerance given, the same pair is measured: perpendicular, not parallel.
        let r = compare(seg((0.0, 0.0), (1e-200, 0.0)), seg((0.0, 0.0), (0.0, 1e200)), Some(1.0)).unwrap();
        assert!(!r.parallel());
        // Ends near ±8e307 with both differences finite, but distances past f64's range.
        assert!(compare(seg((-8e307, 8e307), (-7e307, 9e307)), seg((8e307, -8e307), (9e307, -7e307)), None).is_none());
        // The default tolerance of a huge first line stays finite: perpendicular is not parallel.
        let r = compare(seg((1e300, 0.0), (1.0000000001e300, 0.0)), seg((0.0, 0.0), (0.0, 1e300)), None).unwrap();
        assert!(r.tolerance.is_finite() && !r.parallel(), "offset {} tolerance {}", r.offset, r.tolerance);
    }

    #[test]
    fn proportional_directions_are_exactly_parallel_and_a_tiny_lean_on_a_long_line_is_kept() {
        // 2:5 and 6:15: the same direction, which unit vectors would round apart.
        let r = compare(seg((0.0, 0.0), (2.0, 5.0)), seg((0.0, 1.0), (6.0, 16.0)), Some(0.0)).unwrap();
        assert!(r.parallel() && r.offset == 0.0 && r.angle == 0.0, "offset {} angle {}", r.offset, r.angle);
        // A 1e200-long line rising 1e-200 against a level one: the offset (1e-200) is representable.
        let r = compare(seg((0.0, 0.0), (1e200, 1e-200)), seg((0.0, 0.0), (1e200, 0.0)), Some(0.0)).unwrap();
        assert!(!r.parallel() && r.offset > 0.0, "offset {}", r.offset);
    }

    #[test]
    fn a_long_second_line_does_not_widen_the_tolerance_past_its_coordinates() {
        // A unit line at the origin and a 10000-long one turned by 1e-5: the first line's
        // direction is exact to its rounding (1e-16), so the turn is real.
        let short = seg((0.0, 0.0), (1.0, 0.0));
        let long = seg((0.0, 1.0), (10_000.0, 1.00001));
        let r = compare(short, long, None).unwrap();
        assert!(!r.parallel(), "offset {} under tolerance {}", r.offset, r.tolerance);
        assert!(r.tolerance < r.offset / 100.0, "tolerance {} near offset {}", r.tolerance, r.offset);
        // The same answer as a tolerance given in drawing units.
        assert_eq!(compare(short, long, Some(1e-8)).unwrap().parallel(), r.parallel());
    }

    #[test]
    fn the_shortest_lines_f64_holds_keep_their_angle_and_default_tolerance() {
        // A second line one subnormal step long: its length must not round the angle to 90°.
        let r = compare(seg((0.0, 0.0), (1.0, 2.0)), seg((0.0, 0.0), (5e-324, 0.0)), Some(0.0)).unwrap();
        assert!((r.angle - 2f64.atan().to_degrees()).abs() < 1e-9, "angle {}", r.angle);
        // Two identical such lines: the default tolerance is finite, so they are measured, exactly parallel.
        let tiny = seg((0.0, 0.0), (5e-324, 0.0));
        let r = compare(tiny, tiny, None).unwrap();
        assert!(r.parallel() && r.offset == 0.0 && r.tolerance.is_finite(), "offset {} tolerance {}", r.offset, r.tolerance);
    }

    #[test]
    fn a_line_without_length_is_refused() {
        assert!(compare(seg((1.0, 1.0), (1.0, 1.0)), seg((0.0, 0.0), (1.0, 0.0)), None).is_none());
    }
}
