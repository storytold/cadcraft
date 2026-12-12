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
     {a: [[x,y],[x,y]], b: [[x,y],[x,y]]}, tolerance? (drawing units; default: the rounding of coordinates this large) → \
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

/// Compare segment `b` with segment `a`; `None` when either has no length.
fn compare((a1, a2): (Vec2, Vec2), (b1, b2): (Vec2, Vec2), tolerance: Option<f64>) -> Option<Report> {
    let (u, v) = (a2 - a1, b2 - b1);
    let (l1, l2) = (u.len(), v.len());
    if !(l1 > 0.0 && l2 > 0.0 && l1.is_finite() && l2.is_finite()) {
        return None;
    }
    let c = u.cross(v);
    // The rounding of the coordinates themselves: two lines drawn parallel far from the origin
    // differ by this much without anyone having moved them.
    let size = [a1, a2, b1, b2].iter().flat_map(|p| [p.x.abs(), p.y.abs()]).fold(1.0, f64::max);
    let noise = 1e-12 * size * (l2 / l1).max(1.0);
    Some(Report {
        angle: c.abs().atan2(u.dot(v).abs()).to_degrees(),
        offset: c.abs() / l1,
        length: l2,
        start: u.cross(b1 - a1).abs() / l1,
        end: u.cross(b2 - a1).abs() / l1,
        tolerance: tolerance.filter(|t| t.is_finite() && *t >= 0.0).unwrap_or(noise),
    })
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
    let tolerance = p.get("tolerance").and_then(Value::as_f64);
    if tolerance.is_some_and(|t| !(t.is_finite() && t >= 0.0)) {
        return Err(bad(CMD, "`tolerance` must be 0 or more"));
    }
    Ok(compare(a, b, tolerance).ok_or_else(|| bad(CMD, "a line has no length"))?.json())
}

/// Pick two lines or straight polyline segments, then report how parallel they are.
#[derive(Default)]
pub(super) struct ParallelM {
    first: Option<(Vec2, Vec2)>,
}

impl Interactive for ParallelM {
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
            None => s.echo("A line has no length."),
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
    fn a_line_without_length_is_refused() {
        assert!(compare(seg((1.0, 1.0), (1.0, 1.0)), seg((0.0, 0.0), (1.0, 0.0)), None).is_none());
    }
}
