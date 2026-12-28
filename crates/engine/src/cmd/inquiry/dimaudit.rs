//! DIMAUDIT checks text against the definition points, never the cached DXF measurement.
//! Only explicit overrides can disagree. Labels we can't interpret remain visible for review.
mod chains;
mod labels;

use cadcraft_doc::{DimKind, Dimension, Drawing, EntityKind, EntityStore};
use cadcraft_geom::Vec2;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{bad, qselect::wildcard};
use super::SelfCheck;
use crate::{Result, Session};

pub(super) const PARAMS: &str = "{tolerance?: minimum difference in primary dimension units, angleTolerance?: degrees (both default 0), \
    layers?: [wildcard, ...], layout?: Model or layout name (default all), checkAssociativity?: bool, checkChains?: bool, \
    offset?, limit? (per list, default 200, max 500)} → {checked, flagged, review, nonAssociative, chains, \
    flaggedCount, reviewCount, nonAssociativeCount, chainCount, inBlocks (dimensions inside block definitions, not checked), \
    truncated, incomplete, selfCheck}. \
    Read-only. Each finding identifies its layout, layer and handle for layout.set, select and zoom.object.";

const CMD: &str = "dimaudit";
const MAX_OBJECTS: usize = 5_000_000;
const MAX_DIMENSIONS: usize = 100_000;
const MAX_LIMIT: usize = 500;
const EXCERPT: usize = 512;
const MAX_NAME: usize = 4096;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Options {
    tolerance: f64,
    angle_tolerance: f64,
    layers: Vec<String>,
    layout: Option<String>,
    check_associativity: bool,
    check_chains: bool,
    limit: Option<usize>,
    offset: usize,
}

impl Options {
    fn read(p: &Value, d: &Drawing) -> Result<Self> {
        let given = match p {
            Value::Null => return Ok(Self::default()),
            Value::Object(given) => given,
            _ => return Err(bad(CMD, "expected an object")),
        };
        // The MCP tools count null as not given, and JSON Schema counts 2.0 as an integer.
        let whole = |v: &Value| v.as_f64().filter(|n| n.fract() == 0. && (0. ..u64::MAX as f64).contains(n)).map(|n| json!(n as u64));
        let given = given.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), whole(v).unwrap_or_else(|| v.clone())));
        let opts = Self::deserialize(Value::Object(given.collect())).map_err(|e| bad(CMD, e.to_string()))?;
        if [opts.tolerance, opts.angle_tolerance].iter().any(|v| !v.is_finite() || *v < 0.) {
            return Err(bad(CMD, "tolerance and angleTolerance must be non-negative numbers"));
        }
        if opts.limit.is_some_and(|v| v > MAX_LIMIT) {
            return Err(bad(CMD, format!("limit must be at most {MAX_LIMIT}")));
        }
        if opts.layers.len() > 32 || opts.layers.iter().any(|s| s.trim().is_empty() || s.len() > 1024) {
            return Err(bad(CMD, "expected up to 32 nonempty layer patterns of at most 1024 bytes each"));
        }
        if let Some(name) = &opts.layout
            && !name.eq_ignore_ascii_case("Model")
            && d.layout(name).is_none()
        {
            return Err(bad(CMD, "unknown layout"));
        }
        Ok(opts)
    }

    fn limit(&self) -> usize {
        self.limit.unwrap_or(200)
    }

    fn wants(&self, layer: &str) -> bool {
        self.layers.is_empty() || self.layers.iter().any(|p| wildcard(p, layer))
    }
}

/// Count every match but only materialize the requested rows. Each category pages
/// independently so that many notes cannot hide the first discrepancy.
#[derive(Default)]
struct Page {
    count: usize,
    rows: Vec<Value>,
}

impl Page {
    fn push(&mut self, options: &Options, row: impl FnOnce() -> Value) {
        if self.count >= options.offset && self.rows.len() < options.limit() {
            self.rows.push(row());
        }
        self.count += 1;
    }
}

#[derive(Default)]
struct Report {
    objects: usize,
    checked: usize,
    in_blocks: usize,
    flagged: Page,
    review: Page,
    unattached: Page,
    chains: Page,
    chain_checks: usize,
    chain_visits: usize,
    check: SelfCheck,
}

/// Ignore differences that are just noise from arithmetic on drawing coordinates.
/// A nonzero difference right at the requested threshold counts (#846).
fn discrepancy(a: f64, b: f64, tolerance: f64) -> bool {
    measured_discrepancy(a, b, tolerance, 0.)
}

fn measured_discrepancy(a: f64, b: f64, tolerance: f64, roundoff: f64) -> bool {
    // Bound coordinate noise relative to the measurement. At very large
    // origins a whole coordinate spacing could hide a real discrepancy.
    // Spans under a unit need more than their share, but never their whole length.
    let roundoff = roundoff.min(1e-9 * b.abs().max(1.)).min(b.abs());
    let eps = 8. * f64::EPSILON * a.abs().max(b.abs()).max(1.) + roundoff;
    let delta = (a - b).abs();
    delta > eps && delta + eps >= tolerance
}

/// Far from the origin, rounding each endpoint to f64 can cost more than
/// rounding the measured span. Project half a spacing per endpoint onto
/// the measured axis, in drawing units.
fn endpoint_roundoff(dm: &Dimension) -> f64 {
    let spacing = |v: f64| v.abs() - v.abs().next_down();
    // A common fractional offset cancels in the subtraction.
    let error = |a: f64, b: f64| if a.fract() == b.fract() { 0. } else { (spacing(a) + spacing(b)) * 0.5 };
    let (a, b) = match dm.kind {
        DimKind::Linear { .. } | DimKind::Aligned => (dm.p13.xy(), dm.p14.xy()),
        DimKind::Radius | DimKind::Diameter => (dm.defpt.xy(), dm.p15.xy()),
        DimKind::Ordinate { x_type: true } => return error(dm.defpt.x, dm.p13.x),
        DimKind::Ordinate { x_type: false } => return error(dm.defpt.y, dm.p13.y),
        _ => return 0.,
    };
    let axis = match dm.kind {
        DimKind::Linear { rotation } => Vec2::from_angle(rotation),
        _ => (b - a).normalized(),
    };
    axis.x.abs() * error(a.x, b.x) + axis.y.abs() * error(a.y, b.y)
}

impl Report {
    fn scan(&mut self, d: &Drawing, opts: &Options, name: &str, store: &EntityStore, paper: bool) {
        if opts.layout.as_ref().is_some_and(|layout| !layout.eq_ignore_ascii_case(name)) {
            return;
        }
        let mut spans = Vec::new();
        for e in store.iter() {
            if self.objects == MAX_OBJECTS {
                self.check.cap("objects", MAX_OBJECTS as u64);
                return;
            }
            self.objects += 1;
            let EntityKind::Dimension(dm) = &e.kind else { continue };
            // The wildcard matcher clips very long names. Never match just a prefix.
            let long_name = e.common.layer.len() > MAX_NAME || name.len() > MAX_NAME;
            if !long_name && !opts.wants(&e.common.layer) {
                continue;
            }
            if self.check.found == MAX_DIMENSIONS as u64 {
                self.check.cap("dimensions", MAX_DIMENSIONS as u64);
                return;
            }
            self.check.found(1);
            if long_name {
                self.check.skip("Dimension", "layer or layout name too long", 1);
                self.check.cap("nameBytes", MAX_NAME as u64);
                continue;
            }
            self.checked += 1;
            let chain = opts.check_chains && matches!(dm.kind, DimKind::Linear { .. } | DimKind::Aligned);
            let overridden = !dm.text.is_empty() && dm.text != "<>";
            if !overridden && !chain && !opts.check_associativity {
                continue;
            }
            let associative = dm.assoc.iter().any(|a| crate::assoc::snap_point(d, a).is_some());
            if !overridden && !chain && associative {
                continue;
            }
            let reading = labels::read(d, e, dm, paper);
            let row = || reading.row(e, name, associative);
            if opts.check_associativity && !associative {
                self.unattached.push(opts, row);
            }
            if overridden {
                self.compare(opts, dm, &reading, row);
            }
            if chain && let Some(span) = chains::Span::new(e, dm, &reading) {
                spans.push(span);
            }
        }
        if !spans.is_empty() {
            chains::check(self, opts, name, spans);
        }
    }

    fn compare(&mut self, opts: &Options, dm: &Dimension, reading: &labels::Reading, row: impl Fn() -> Value) {
        if let Some(reason) = reading.review {
            self.review.push(opts, || {
                let mut r = row();
                r["reason"] = json!(reason);
                r["override"] = json!(excerpt(&dm.text));
                if dm.text.len() > EXCERPT {
                    r["textTruncated"] = json!(true);
                }
                r
            });
        } else if let Some(v) = reading.number {
            let tolerance = if reading.angular { opts.angle_tolerance } else { opts.tolerance };
            // An override can be more precise than the normal label. Apply
            // endpoint uncertainty only to the geometry, in primary units.
            let roundoff = endpoint_roundoff(dm) * reading.factor;
            if discrepancy(v, reading.rounded, 0.) && measured_discrepancy(v, reading.expected, tolerance, roundoff) {
                self.flagged.push(opts, || {
                    let mut r = row();
                    r["delta"] = json!((v - reading.expected).abs());
                    r
                });
            }
        }
    }

    fn json(mut self, opts: &Options) -> Value {
        self.check.analyzed(self.checked as u64);
        let incomplete = !self.check.caps.is_empty();
        let truncated =
            [&self.flagged, &self.review, &self.unattached, &self.chains].iter().any(|p| p.count > opts.offset.saturating_add(p.rows.len()));
        let mut message =
            format!("Dimensions checked: {}. Differences: {}. Labels to review: {}.", self.checked, self.flagged.count, self.review.count);
        if opts.check_associativity {
            message.push_str(&format!(" Unattached: {}.", self.unattached.count));
        }
        if opts.check_chains {
            message.push_str(&format!(" Chain differences: {} of {} checked.", self.chains.count, self.chain_checks));
        }
        if self.in_blocks > 0 {
            message.push_str(&format!(" Not checked inside blocks: {}.", self.in_blocks));
        }
        if truncated {
            message.push_str(" More results available.");
        }
        if incomplete {
            message.push_str(" Incomplete audit. See selfCheck for limits.");
        }
        json!({
            "checked": self.checked, "flagged": self.flagged.rows, "flaggedCount": self.flagged.count,
            "review": self.review.rows, "reviewCount": self.review.count,
            "nonAssociative": self.unattached.rows, "nonAssociativeCount": self.unattached.count,
            "chains": self.chains.rows, "chainCount": self.chains.count, "chainsChecked": self.chain_checks,
            "inBlocks": self.in_blocks,
            "checkAssociativity": opts.check_associativity, "checkChains": opts.check_chains,
            "limit": opts.limit(), "offset": opts.offset, "truncated": truncated, "incomplete": incomplete,
            "selfCheck": self.check.to_json(), "message": message
        })
    }
}

/// Clip long text only for the report. Never parse a clipped number.
fn excerpt(s: &str) -> String {
    if s.len() <= EXCERPT { s.to_owned() } else { format!("{}…", &s[..s.floor_char_boundary(EXCERPT)]) }
}

pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let opts = Options::read(p, d)?;
    let mut report = Report::default();
    report.scan(d, &opts, "Model", &d.model, false);
    for layout in d.layouts.iter() {
        report.scan(d, &opts, &layout.name, &layout.entities, true);
    }
    // A block can appear anywhere at any scale, so a label inside it has no one length to
    // check or place to show. Say so rather than let the drawing look clean.
    let inside = d.blocks.values().flat_map(|b| b.entities.iter());
    report.in_blocks = inside.filter(|e| matches!(e.kind, EntityKind::Dimension(_)) && opts.wants(&e.common.layer)).count();
    Ok(report.json(&opts))
}
