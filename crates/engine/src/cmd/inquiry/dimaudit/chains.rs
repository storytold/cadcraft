//! DIMCONTINUE and DIMBASELINE leave ordinary dimensions, with no chain id.
//! Only infer a chain where the measured endpoints join up, and the parts
//! follow the overall span in one direction, on one layer and at one scale.
use std::collections::HashMap;

use cadcraft_doc::{DimKind, Dimension, Entity, Handle};
use cadcraft_geom::Vec2;
use serde_json::json;

use super::{Options, Report, discrepancy, labels::Reading};

/// Bound work even for a fan of thousands of dimensions at the same origin.
const MAX_VISITS: usize = 1_000_000;
const MAX_HANDLES: usize = 128;

pub(super) struct Span<'a> {
    handle: Handle,
    layer: &'a str,
    start: Vec2,
    end: Vec2,
    z: f64,
    factor: f64,
    value: f64,
}

impl<'a> Span<'a> {
    pub fn new(e: &'a Entity, dm: &Dimension, reading: &Reading) -> Option<Self> {
        let (a, b) = (dm.p13.xy(), dm.p14.xy());
        if a == b || !a.is_finite() || !b.is_finite() || dm.p13.z != dm.p14.z {
            return None;
        }
        // A projected length whose extension origins aren't on the measured
        // line need not describe the same run of objects.
        if let DimKind::Linear { rotation } = dm.kind
            && (b - a).normalized().cross(Vec2::from_angle(rotation)).abs() > 1e-10
        {
            return None;
        }
        let (start, end) = if a.x < b.x || (a.x == b.x && a.y < b.y) { (a, b) } else { (b, a) };
        Some(Self { handle: e.handle, layer: &e.common.layer, start, end, z: dm.p13.z, factor: reading.factor, value: reading.number? })
    }
}

/// An exact join, including either spelling of zero. A tolerance for the
/// written lengths must never bridge a gap between unrelated objects.
fn key(v: Vec2) -> (u64, u64) {
    ((v.x + 0.).to_bits(), (v.y + 0.).to_bits())
}

struct Parts {
    handles: Vec<String>,
    count: usize,
    sum: f64,
}

type Starts<'a> = HashMap<(u64, u64), Vec<&'a Span<'a>>>;

fn parts(total: &Span<'_>, starts: &Starts<'_>, visits: &mut usize) -> Option<Parts> {
    let dir = (total.end - total.start).normalized();
    let mut at = total.start;
    let mut parts = Parts { handles: Vec::new(), count: 0, sum: 0. };
    let mut correction = 0.;
    while at != total.end {
        let mut next = None;
        let mut nearest = f64::INFINITY;
        let mut tied = false;
        for part in starts.get(&key(at))? {
            *visits += 1;
            if *visits > MAX_VISITS {
                return None;
            }
            if part.handle == total.handle || part.z != total.z || part.factor != total.factor || !part.layer.eq_ignore_ascii_case(total.layer) {
                continue;
            }
            let v = part.end - at;
            let length = v.dot(dir);
            if length <= 0. || (total.end - part.end).dot(dir) < 0. || v.cross(dir).abs() > length * 1e-10 {
                continue;
            }
            // A shorter span may itself have an overall baseline dimension.
            // Never choose between two labels for the same part.
            if length < nearest {
                next = Some(part);
                nearest = length;
                tied = false;
            } else if length == nearest {
                tied = true;
            }
        }
        if tied {
            return None;
        }
        let part = next?;
        at = part.end;
        // Compensate for lost low bits so a thousand tenths still add up
        // to a hundred even at zero tolerance.
        let add = part.value - correction;
        let sum = parts.sum + add;
        correction = (sum - parts.sum) - add;
        parts.sum = sum;
        parts.count += 1;
        if parts.handles.len() < MAX_HANDLES {
            parts.handles.push(part.handle.hex());
        }
    }
    (parts.count >= 2 && parts.sum.is_finite()).then_some(parts)
}

pub(super) fn check(report: &mut Report, opts: &Options, layout: &str, spans: Vec<Span<'_>>) {
    let mut starts = Starts::new();
    for span in &spans {
        starts.entry(key(span.start)).or_default().push(span);
    }
    for total in &spans {
        let parts = parts(total, &starts, &mut report.chain_visits);
        if report.chain_visits > MAX_VISITS {
            report.check.cap("chainVisits", MAX_VISITS as u64);
            return;
        }
        let Some(parts) = parts else { continue };
        report.chain_checks += 1;
        if discrepancy(total.value, parts.sum, opts.tolerance) {
            report.chains.push(opts, || {
                json!({
                    "layout": layout, "layer": total.layer, "handle": total.handle.hex(),
                    "parts": parts.handles, "partCount": parts.count, "partsTruncated": parts.count > MAX_HANDLES,
                    "sum": parts.sum, "overall": total.value, "delta": (parts.sum - total.value).abs()
                })
            });
        }
    }
}
