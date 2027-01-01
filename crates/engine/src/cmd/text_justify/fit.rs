//! TEXTFIT: stretch or shrink a single-line text between two points, its height kept.

use cadcraft_doc::{Drawing, EntityKind, HAlign, Handle, Text, VAlign};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

use super::{Frame, frame, runs_down, two_points};
use crate::cmd::machines::{SelOutcome, SelectPhase, number};
use crate::cmd::props::LeftOut;
use crate::cmd::{CommandSpec, bad, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new("textfit", "Fit Text", run)
        .menu(&["Tools", "Additional Tools", "Fit Text"])
        .params(
            "{handle | handles? (default the selection; TEXT and attribute definitions, not in a vertical style), \
             one of: end ([x, y]: how far the text runs, measured along it), width (its new width, the same for each text), \
             start? ([x, y]: where the text starts; default where it does)} \
             → {changed, ignored, locked, widthFactor (of the last text)}. The width factor changes, the height and the angle do not",
        )
        .interactive(|_| Ok(Box::new(FitM::default())))
}

/// Width factors a text can take.
const FACTORS: std::ops::RangeInclusive<f64> = 0.01..=100.0;

/// How far the text is to run.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reach {
    To(Vec2),
    Width(f64),
}

/// `t` as it is drawn, and its frame.
fn drawn(d: &Drawing, t: &Text) -> (Text, Frame) {
    let mut t = Text { height: d.text_height(t), ..t.clone() };
    if two_points(t.halign) && t.align_pt.is_none_or(|end| t.insert.xy().dist(end.xy()) < 1e-12) {
        // With no second point it is drawn as it is, from the first.
        t.halign = HAlign::Left;
        t.align_pt = None;
    }
    let f = frame(d, &t);
    (t, f)
}

/// `t` from `start` (default where it starts) as far as `reach`, or why it can't be.
fn fitted(d: &Drawing, t: &Text, start: Option<Vec2>, reach: Reach) -> std::result::Result<Text, String> {
    let (sized, f) = drawn(d, t);
    let start = start.unwrap_or(f.start);
    let width = match reach {
        Reach::Width(w) => w,
        // Along the text: a point off its line, as at a cell's edge, does not turn it.
        // One written backwards runs the other way.
        Reach::To(p) => (p - start).dot(Vec2::from_angle(f.rot)) * if f.backwards { -1.0 } else { 1.0 },
    };
    if !(width.is_finite() && width > 0.0) {
        return Err("The text must end after it starts.".into());
    }
    if !(f.width.is_finite() && f.width > 0.0) {
        return Err("The text has no width to change.".into());
    }
    let factor = f.wf * width / f.width;
    if !FACTORS.contains(&factor) {
        return Err(format!("The width factor would be {factor:.4}; it can be {} to {}.", FACTORS.start(), FACTORS.end()));
    }
    let z = t.insert.z;
    let between = two_points(sized.halign);
    let mut new = Text { height: f.height, width_factor: factor, rotation: f.rot, ..sized };
    if between {
        // Aligned text would change its height with its width, so it becomes fit text.
        new.halign = HAlign::Fit;
        // The baseline already includes the vertical justification offset.
        let at = t.insert.xy() + (start - f.start);
        new.insert = at.to3(z);
        new.align_pt = Some(Vec2::polar(at, width, f.rot).to3(z));
        return Ok(new);
    }
    // Justified elsewhere than at its start, the text grew about that point: move it back.
    let by = start - frame(d, &new).start;
    let at = new.justify_point() + by;
    new.insert = at.to3(z);
    new.align_pt = if (new.halign, new.valign) == (HAlign::Left, VAlign::Baseline) { None } else { Some(at.to3(z)) };
    Ok(new)
}

/// Whether `new`, from [`fitted`], is drawn as `old` is: the text had that width and start already.
fn as_it_was(old: &Text, new: &Text) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0);
    // Rounding grows with the distance from the origin, and a move that small is none.
    let at = |a: Vec2, b: Vec2| a.dist(b) <= 1e-9 * old.height.abs() + 16.0 * f64::EPSILON * a.len().max(b.len());
    let placed = if two_points(new.halign) {
        at(old.insert.xy(), new.insert.xy()) && old.align_pt.zip(new.align_pt).is_some_and(|(a, b)| at(a.xy(), b.xy()))
    } else {
        near(old.rotation, new.rotation) && at(old.justify_point(), new.justify_point())
    };
    placed && (old.halign, old.valign) == (new.halign, new.valign) && near(old.height, new.height) && near(old.width_factor, new.width_factor)
}

/// The single-line text of an object that can be fitted.
fn text_of(kind: &mut EntityKind) -> Option<&mut Text> {
    match kind {
        EntityKind::Text(t) => Some(t),
        EntityKind::AttDef(a) if a.multiline.is_none() => Some(&mut a.text),
        _ => None,
    }
}

/// Whether the letters of `t` stand below each other: the width factor doesn't change how far such
/// a text runs.
fn is_column(d: &Drawing, t: &Text) -> bool {
    d.text_style(&t.style).is_some_and(|ts| runs_down(&cadcraft_render::style_font(ts)))
}

fn apply(s: &mut Session, hs: Vec<Handle>, start: Option<Vec2>, reach: Reach) -> Result<Value> {
    let (free, left_out) = LeftOut::split(s, hs)?;
    let d = s.doc()?;
    let mut edits = Vec::new();
    let mut factor = Value::Null;
    for h in &free {
        let Some(e) = d.entity(*h) else { continue };
        let mut kind = e.kind.clone();
        let Some(t) = text_of(&mut kind).filter(|t| !is_column(d, t)) else { continue };
        let new = fitted(d, t, start, reach).map_err(|why| bad("textfit", why))?;
        factor = json!(new.width_factor);
        if !as_it_was(t, &new) {
            *t = new;
            edits.push((*h, kind));
        }
    }
    let changed = edits.len();
    if changed > 0 {
        // Only then: `doc_mut` records an undo step.
        let d = s.doc_mut()?;
        for (h, k) in edits {
            d.modify_entity(h, |e| e.kind = k)?;
        }
    }
    let mut r = json!({ "changed": changed, "ignored": free.len() - changed, "widthFactor": factor });
    left_out.add_to(&mut r, changed);
    Ok(r)
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let point = |k: &str| match given(k) {
        None => Ok(None),
        Some(_) => crate::cmd::point_param(p, k).map(Some).ok_or_else(|| bad("textfit", format!("`{k}` must be a point [x, y]"))),
    };
    let reach = match (point("end")?, given("width")) {
        (Some(e), None) => Reach::To(e),
        (None, Some(w)) => Reach::Width(w.as_f64().ok_or_else(|| bad("textfit", "`width` must be a number"))?),
        _ => return Err(bad("textfit", "give one of `end` or `width`")),
    };
    let start = point("start")?;
    let hs = targets(s, p)?;
    if hs.len() > 1 && (start.is_some() || matches!(reach, Reach::To(_))) {
        return Err(bad("textfit", "`start` and `end` place one text; give `width` for several"));
    }
    apply(s, hs, start, reach)
}

struct FitM {
    sel: SelectPhase,
    picked: Option<Handle>,
    start: Option<Vec2>,
    /// The start point is being asked for.
    asks_start: bool,
}

impl Default for FitM {
    fn default() -> Self {
        FitM { sel: SelectPhase::single(), picked: None, start: None, asks_start: false }
    }
}

impl FitM {
    /// Take the first text of `hs` that can be fitted, or say why there is none.
    fn take(&mut self, s: &mut Session, hs: &[Handle]) -> Result<()> {
        let d = s.doc()?;
        let mut column = false;
        self.picked = hs.iter().copied().find(|h| {
            let Some(mut kind) = d.entity(*h).map(|e| e.kind.clone()) else { return false };
            let down = text_of(&mut kind).map(|t| is_column(d, t));
            column |= down == Some(true);
            down == Some(false)
        });
        match self.picked {
            Some(h) => {
                if let Err(e) = LeftOut::refuse(s, h) {
                    s.echo(e.to_string());
                    self.picked = None;
                }
            }
            None if column => s.echo("Text in a vertical style has no width to fit."),
            None => s.echo("Object selected is not single-line text."),
        }
        if self.picked.is_none() {
            self.sel = SelectPhase::single();
            s.set_selection(Vec::new());
        }
        Ok(())
    }

    fn text(&self, s: &Session) -> Option<Text> {
        let mut kind = s.doc().ok()?.entity(self.picked?)?.kind.clone();
        text_of(&mut kind).cloned()
    }

    /// Where the text starts, or will.
    fn from(&self, s: &Session) -> Option<Vec2> {
        self.start.or_else(|| Some(drawn(s.doc().ok()?, &self.text(s)?).1.start))
    }
}

impl Interactive for FitM {
    fn name(&self) -> &'static str {
        "TEXTFIT"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let pre = SelectPhase::begin(s);
        if pre.done {
            self.take(s, &pre.picked)?;
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        if self.picked.is_none() {
            return Prompt::new("Select text to stretch or shrink", Accept::SELECT);
        }
        if self.asks_start {
            return Prompt::new("Specify start point", Accept::POINT);
        }
        Prompt::new("Specify end point", Accept::POINT_OR_NUMBER).kw(&["Start point"]).base_opt(self.from(s))
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        let Some(h) = self.picked else {
            match self.sel.feed(s, &i)? {
                SelOutcome::More => {}
                SelOutcome::Empty => return Ok(Step::Done),
                SelOutcome::Done(hs) => {
                    let said = s.log_mark();
                    self.take(s, &hs)?;
                    if self.picked.is_none() {
                        s.fail_line(&s.log_since(said).join(" "));
                    }
                }
            }
            return Ok(Step::Continue);
        };
        let reach = match i {
            Input::Point(p) if self.asks_start => {
                self.start = Some(p);
                self.asks_start = false;
                return Ok(Step::Continue);
            }
            Input::Point(p) => Reach::To(p),
            Input::Keyword(_) => {
                self.asks_start = true;
                return Ok(Step::Continue);
            }
            Input::Text(t) if !self.asks_start => match number(&t) {
                Some(w) => Reach::Width(w),
                None => {
                    s.echo("Requires a point or a width.");
                    return Ok(Step::Continue);
                }
            },
            Input::Enter if self.asks_start => {
                self.asks_start = false;
                return Ok(Step::Continue);
            }
            Input::Enter => return Ok(Step::Done),
            _ => return Ok(Step::Continue),
        };
        let why = self.text(s).and_then(|t| fitted(s.doc().ok()?, &t, self.start, reach).err());
        if let Some(why) = why {
            s.refuse(why);
            return Ok(Step::Continue);
        }
        apply(s, vec![h], self.start, reach)?;
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        if self.asks_start {
            return Vec::new();
        }
        let new = self.text(s).zip(s.doc().ok()).and_then(|(t, d)| fitted(d, &t, self.start, Reach::To(c)).ok());
        new.map(EntityKind::Text).into_iter().collect()
    }
}
