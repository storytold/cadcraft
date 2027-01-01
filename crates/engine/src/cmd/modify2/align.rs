use super::{
    Accept, EntityKind, Handle, Input, Interactive, Mat3, Prompt, Result, SelOutcome, SelectPhase, Session, Step, Value, Vec2, bad, bool_or, curves,
    json, line, other, targets,
};
use crate::cmd::point3_value;

// =====================================================================================
// ALIGN
// =====================================================================================

/// A point of a pair, with its height when it was given one.
#[derive(Clone, Copy)]
struct Place {
    p: Vec2,
    z: Option<f64>,
}

/// What ALIGN does to the objects: `m` seen from above, scaling by `f`, and the height of the
/// first source point landing at that of its destination. Without `heights` they keep theirs.
struct Alignment {
    m: Mat3,
    f: f64,
    heights: Option<(f64, f64)>,
}

/// How far, as a part of its length, a short pair may miss what is asked of it.
const FIT: f64 = 1e-4;

/// How far a pair of any length may: what coordinates copied at the four decimals the command line
/// shows are rounded by. Each is up to 0.00005 off, so the vector between two points up to 0.0001
/// along each axis, 0.00018 in all; that of the source and that of the destination, 0.00035.
const ROUNDED: f64 = 4e-4;

/// The most a pair `len` long may miss by. Coordinates scaled by `k` have their rounding scaled too.
fn slack(len: f64, k: f64) -> f64 {
    (FIT * len).min(ROUNDED * k.max(1.0))
}

/// The move that takes `s1` to `d1` and turns the direction of `s2` to that of `d2`, with `scale`
/// also its length. Objects turn about the Z axis only. With four heights, check that the chosen
/// scale can achieve the requested rise. If the second pair lacks a height, take its rotation and
/// scale from XY, and apply that scale to Z only when the first pair provides both heights.
fn alignment(s1: Place, d1: Place, pair2: Option<(Place, Place)>, scale: bool) -> Result<Alignment> {
    let heights = s1.z.zip(d1.z);
    let mut a = Alignment { m: Mat3::translate(d1.p - s1.p), f: 1.0, heights };
    let Some((s2, d2)) = pair2 else { return Ok(a) };
    let (vs, vd) = (s2.p - s1.p, d2.p - d1.p);
    let rises = heights.zip(s2.z.zip(d2.z)).map(|((zs1, zd1), (zs2, zd2))| (zs2 - zs1, zd2 - zd1));
    let (rs, rd) = rises.unwrap_or((0.0, 0.0));
    let (run_s, run_d) = (vs.len(), vd.len());
    let (ls, ld) = (run_s.hypot(rs), run_d.hypot(rd));
    if ls <= 1e-12 || ld <= 1e-12 {
        return Ok(a);
    }
    let (upright_s, upright_d) = (run_s <= slack(ls, 1.0), run_d <= slack(ld, 1.0));
    let can_turn = run_s > 0.0 && run_d > 0.0;
    let mut turn = can_turn && !(upright_s && upright_d);
    a.f = if scale { ld / ls } else { 1.0 };
    if rises.is_some() {
        let tolerance = slack(ld, a.f);
        let rise_miss = rs * a.f - rd;
        // An unscaled turn can leave different horizontal lengths. A vertical direction can
        // only match a horizontal run small enough to come from rounding.
        let run_miss = if scale || !can_turn { run_s * a.f - run_d } else { 0.0 };
        if run_miss.hypot(rise_miss) > tolerance {
            return Err(other("The second pair of points tilts the objects out of the XY plane; ALIGN cannot do that."));
        }
        // Even a small horizontal direction can matter once the source has been scaled up, and two
        // upright pairs leaning opposite ways miss each other without a turn.
        if can_turn && (vs * a.f - vd).len().hypot(rise_miss) > tolerance {
            turn = true;
        }
    }
    if turn {
        a.m = Mat3::rotate_about(d1.p, vd.angle() - vs.angle()).then_before(a.m);
    }
    if scale {
        a.m = Mat3::scale_about(d1.p, a.f).then_before(a.m);
    }
    Ok(a)
}

/// The objects aligned, and those of them whose height could not be changed.
fn align(s: &mut Session, hs: &[Handle], a: &Alignment) -> Result<(Vec<Handle>, Vec<Handle>)> {
    let Some((from, to)) = a.heights else {
        return Ok((crate::cmd::modify::transform_entities(s, hs, &a.m, false)?, Vec::new()));
    };
    let done = crate::cmd::modify::align_entities(s, hs, &a.m, a.f, (from, to))?;
    let mut kept = Vec::new();
    let moves_zero = (to - from * a.f).abs() > 1e-9;
    if moves_zero || a.f != 1.0 {
        let d = s.doc()?;
        kept.extend(done.iter().copied().filter(|h| {
            d.entity(*h).is_some_and(|e| match &e.kind {
                EntityKind::Spline(_) | EntityKind::Region(_) | EntityKind::Wipeout(_) => moves_zero,
                // OLE frames can have stored Z coordinates. A scale can affect them even if Z 0 stays put.
                EntityKind::Unknown(u) => u.is_ole_frame(),
                _ => false,
            })
        }));
    }
    if !kept.is_empty() {
        s.echo(format!("ALIGN could not apply the requested height change to {} object(s).", kept.len()));
    }
    Ok((done, kept))
}

/// The point `key` of ALIGN's parameters, with a height only when `v` gives one.
fn place_param(key: &str, v: &Value) -> Result<Option<Place>> {
    let given = match v {
        Value::Array(a) => a.len() > 2,
        Value::String(t) => t.matches(',').count() == 2,
        _ => v.get("z").is_some(),
    };
    Ok(point3_value("align", key, v)?.map(|q| Place { p: q.xy(), z: given.then_some(q.z) }))
}

pub(super) fn run_align(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let point = |key: &str| p.get(key).map_or(Ok(None), |v| place_param(key, v));
    let required = |key: &str| point(key)?.ok_or_else(|| bad("align", format!("`{key}` ([x, y] or [x, y, z]) is required")));
    let (s1, d1) = (required("s1")?, required("d1")?);
    let a = alignment(s1, d1, point("s2")?.zip(point("d2")?), bool_or(p, "scale", false))?;
    let (done, kept) = align(s, &hs, &a)?;
    let hex = |hs: &[Handle]| hs.iter().map(|h| h.hex()).collect::<Vec<_>>();
    Ok(json!({ "handles": hex(&done), "skipped": crate::cmd::modify::skipped_json(s, &hs), "height_kept": hex(&kept) }))
}

#[derive(Default)]
pub(super) struct AlignM {
    sel: SelectPhase,
    objs: Vec<Handle>,
    /// Source and destination points in turn, with their heights ([`Session::point_height`]).
    pts: Vec<Place>,
    /// The last point given was refused as tilting the objects.
    refused: bool,
    ask_scale: bool,
}

impl AlignM {
    fn finish(&mut self, s: &mut Session, scale: bool) -> Result<Step> {
        let (Some(s1), Some(d1)) = (self.pts.first().copied(), self.pts.get(1).copied()) else { return Ok(Step::Cancel) };
        let pair2 = self.pts.get(2).copied().zip(self.pts.get(3).copied());
        let a = match alignment(s1, d1, pair2, scale) {
            Ok(a) => a,
            Err(e) => {
                self.pts.truncate(3);
                self.ask_scale = false;
                self.refused = true;
                return Err(e);
            }
        };
        if let Err(e) = align(s, &self.objs, &a) {
            // With the first pair at another height, neither answer to the scale question can
            // get an object past a refusal that depends on the heights: end the command.
            if a.heights.is_some_and(|(from, to)| (to - from).abs() > 1e-9) {
                s.echo(e.to_string());
                return Ok(Step::Cancel);
            }
            return Err(e);
        }
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }
}

impl Interactive for AlignM {
    fn name(&self) -> &'static str {
        "ALIGN"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        if self.sel.done {
            self.objs = self.sel.picked.clone();
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if !self.sel.done {
            return self.sel.prompt();
        }
        if self.ask_scale {
            return Prompt::new("Scale objects based on alignment points?", curves::KW).kw(&["Yes", "No"]).default("N");
        }
        match self.pts.len() {
            0 => Prompt::new("Specify first source point", Accept::POINT),
            1 => Prompt::new("Specify first destination point", Accept::POINT).base_opt(self.pts.first().map(|q| q.p)),
            2 => Prompt::new("Specify second source point", Accept::POINT),
            3 => Prompt::new("Specify second destination point", Accept::POINT).base_opt(self.pts.get(2).map(|q| q.p)),
            _ => Prompt::new("Specify third source point or <continue>", Accept::POINT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if !self.sel.done {
            return match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => Ok(Step::Cancel),
                SelOutcome::Done(hs) => {
                    self.objs = hs;
                    Ok(Step::Continue)
                }
            };
        }
        if self.ask_scale {
            let yes = matches!(&i, Input::Keyword(k) | Input::Text(k) if k.to_ascii_lowercase().starts_with('y'));
            return self.finish(s, yes);
        }
        match i {
            Input::Point(p) => {
                let p = Place { p, z: s.point_height() };
                if self.pts.len() < 4 {
                    if let [s1, d1, s2] = self.pts[..] {
                        // The scale choice comes later. Keep a destination if either choice can fit.
                        let pair = Some((s2, p));
                        self.refused = true;
                        if alignment(s1, d1, pair, false).is_err() {
                            alignment(s1, d1, pair, true)?;
                        }
                        self.refused = false;
                    }
                    self.pts.push(p);
                } else {
                    s.echo("Third pair ignored (2D align).");
                    self.ask_scale = true;
                }
                Ok(Step::Continue)
            }
            Input::Enter => match self.pts.len() {
                n if n >= 4 => {
                    self.ask_scale = true;
                    Ok(Step::Continue)
                }
                // The first pair alone is not what was asked for.
                3 if self.refused => Ok(Step::Cancel),
                2 | 3 => {
                    self.pts.truncate(2);
                    self.finish(s, false)
                }
                _ => Ok(Step::Cancel),
            },
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<EntityKind> {
        match self.pts.as_slice() {
            [a] | [_, _, a] => vec![line(a.p, c)],
            _ => Vec::new(),
        }
    }
}
