use super::{
    Accept, EntityKind, Handle, Input, Interactive, Mat3, Prompt, Result, SelOutcome, SelectPhase, Session, Step, Value, Vec2, bad, bool_or, curves,
    json, line, other, targets,
};
use crate::cmd::point3_value;
use cadcraft_geom::Vec3;

// =====================================================================================
// ALIGN
// =====================================================================================

/// What ALIGN does to the objects: `m` seen from above, scaling by `f`, and the height of the
/// first source point landing at that of its destination.
struct Alignment {
    m: Mat3,
    f: f64,
    heights: (f64, f64),
}

/// The move that takes `s1` to `d1` and turns the direction of `s2` to that of `d2`, with `scale`
/// also its length. Objects turn about the Z axis only: two pairs that tilt them are refused.
fn alignment(s1: Vec3, d1: Vec3, pair2: Option<(Vec3, Vec3)>, scale: bool) -> Result<Alignment> {
    let mut a = Alignment { m: Mat3::translate(d1.xy() - s1.xy()), f: 1.0, heights: (s1.z, d1.z) };
    let Some((s2, d2)) = pair2 else { return Ok(a) };
    let (vs, vd) = (s2 - s1, d2 - d1);
    let (ls, ld) = (vs.len(), vd.len());
    if ls <= 1e-12 || ld <= 1e-12 {
        return Ok(a);
    }
    // How steep each direction is: turning about Z keeps it.
    if (vs.z / ls - vd.z / ld).abs() > 1e-9 {
        return Err(other("The second pair of points tilts the objects out of the XY plane; ALIGN cannot do that."));
    }
    a.m = Mat3::rotate_about(d1.xy(), vd.xy().angle() - vs.xy().angle()).then_before(a.m);
    if scale {
        a.f = ld / ls;
        a.m = Mat3::scale_about(d1.xy(), a.f).then_before(a.m);
    }
    Ok(a)
}

fn align(s: &mut Session, hs: &[Handle], a: &Alignment) -> Result<Vec<Handle>> {
    crate::cmd::modify::place_entities(s, hs, &a.m, a.f, a.heights, false)
}

pub(super) fn run_align(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let point = |key: &str| p.get(key).map_or(Ok(None), |v| point3_value("align", key, v));
    let required = |key: &str| point(key)?.ok_or_else(|| bad("align", format!("`{key}` ([x, y] or [x, y, z]) is required")));
    let (s1, d1) = (required("s1")?, required("d1")?);
    let a = alignment(s1, d1, point("s2")?.zip(point("d2")?), bool_or(p, "scale", false))?;
    let r = align(s, &hs, &a)?;
    Ok(json!({ "handles": r.iter().map(|h| h.hex()).collect::<Vec<_>>(), "skipped": crate::cmd::modify::skipped_json(s, &hs) }))
}

#[derive(Default)]
pub(super) struct AlignM {
    sel: SelectPhase,
    objs: Vec<Handle>,
    /// Source and destination points in turn, with their heights ([`Session::point_z`]).
    pts: Vec<Vec3>,
    ask_scale: bool,
}

impl AlignM {
    fn finish(&self, s: &mut Session, scale: bool) -> Result<Step> {
        let (Some(s1), Some(d1)) = (self.pts.first().copied(), self.pts.get(1).copied()) else { return Ok(Step::Cancel) };
        let pair2 = self.pts.get(2).copied().zip(self.pts.get(3).copied());
        align(s, &self.objs, &alignment(s1, d1, pair2, scale)?)?;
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
            1 => Prompt::new("Specify first destination point", Accept::POINT).base_opt(self.pts.first().map(|p| p.xy())),
            2 => Prompt::new("Specify second source point", Accept::POINT),
            3 => Prompt::new("Specify second destination point", Accept::POINT).base_opt(self.pts.get(2).map(|p| p.xy())),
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
                let p = p.to3(s.point_z());
                if self.pts.len() < 4 {
                    if let [s1, d1, s2] = self.pts[..] {
                        // Refused here, the prompt asks for another destination point.
                        alignment(s1, d1, Some((s2, p)), false)?;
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
            [a] | [_, _, a] => vec![line(a.xy(), c)],
            _ => Vec::new(),
        }
    }
}
