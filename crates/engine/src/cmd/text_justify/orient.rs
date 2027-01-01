//! TORIENT: turn texts about their own middles, to read upright or all at one angle.

use std::f64::consts::PI;

use cadcraft_doc::{Attrib, Drawing, EntityKind, HAlign, Handle, MText, Text, VAlign};
use cadcraft_geom::{Bounds2, Mat3, Vec2, Vec3};
use serde_json::{Value, json};

use super::{frame, runs_down, text_anchor};
use crate::cmd::machines::{SelOutcome, SelectPhase};
use crate::cmd::props::LeftOut;
use crate::cmd::{CommandSpec, bad, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new("torient", "Rotate Text in Place", run)
        .menu(&["Tools", "Additional Tools", "Rotate Text in Place"])
        .params(
            "{handles? (default the selection; TEXT, MTEXT, attribute definitions and the attributes of block references), \
             angle? (degrees, as TEXT's rotation; default: a text that is upside down in the UCS is turned half way round, so that it \
             reads from the bottom or the right, and the others stay)} \
             → {changed, ignored, locked}. Each text turns about its own middle",
        )
        .interactive(|_| Ok(Box::new(OrientM::default())))
}

/// The way texts are to face.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Facing {
    /// Upright or on their left side, seen along a UCS whose X axis is at this angle.
    Readable(f64),
    /// Along this direction, in radians.
    Along(f64),
}

/// Angles closer than this are one: a file's rotations are rounded.
const SAME: f64 = 1e-6;

impl Facing {
    /// How far to turn a text that faces `rot`; none when it faces the right way.
    fn turn(self, rot: f64) -> Option<f64> {
        let by = match self {
            // From just past straight up round to straight down.
            Facing::Readable(ucs) => {
                let past_up = (rot - ucs - PI / 2.0 - SAME).rem_euclid(2.0 * PI);
                if past_up <= PI { PI } else { 0.0 }
            }
            Facing::Along(a) => (a - rot + PI).rem_euclid(2.0 * PI) - PI,
        };
        (by.is_finite() && by.abs() > SAME).then_some(by)
    }
}

/// The middle of what is drawn across a text that faces `rot`, at half its height: `middle` is the
/// middle of its box. Slanted letters lean out of the box, and lines can be shorter than it. Up and
/// down the box counts, not the letters: `Room` and `gym` turned side by side stay in one line. The
/// box is one letter high, so of a `column` (a vertical style) what is drawn counts both ways.
fn middle_of(drawn: impl Iterator<Item = Vec2>, middle: Vec2, rot: f64, column: bool) -> Vec2 {
    let drawn = Bounds2::from_points(drawn.map(|p| p.rotate(-rot)));
    if drawn.is_empty() {
        return middle;
    }
    let up = if column { drawn.center().y } else { middle.rotate(-rot).y };
    Vec2::new(drawn.center().x, up).rotate(rot)
}

/// The turn that makes `t` face as asked, about its middle; none when it already does.
fn text_turn(d: &Drawing, t: &Text, facing: Facing) -> Option<(Vec2, f64)> {
    let sized = Text { height: d.text_height(t), ..t.clone() };
    let f = frame(d, &sized);
    // Written backwards and upside down, a text looks turned half way round.
    let seen = if f.backwards && f.upside_down { f.rot + PI } else { f.rot };
    let by = facing.turn(seen)?;
    let shaped = cadcraft_render::place_text_entity(d, t, &t.value).0;
    let middle =
        middle_of(shaped.outlines().into_iter().flatten(), text_anchor(&sized, &f, (HAlign::Center, VAlign::Middle)), f.rot, runs_down(&f.font));
    (middle.x.is_finite() && middle.y.is_finite()).then_some((middle, by))
}

/// [`text_turn`] for an MTEXT: about the middle of its lines, not of the column they are set in,
/// so that a short line in a wide column stays where it is seen.
fn mtext_turn(d: &Drawing, m: &MText, facing: Facing) -> Option<(Vec2, f64)> {
    let by = facing.turn(m.rotation)?;
    let probe = MText { insert: Vec3::new(0.0, 0.0, 0.0), rotation: 0.0, ..m.clone() };
    let laid = cadcraft_render::layout_mtext_entity(d, &probe);
    // The layout's box is as wide as the column; with nothing drawn the text turns where it is.
    let drawn = laid.strokes.iter().any(|s| !s.is_empty());
    let column = d.text_style(&m.style).is_some_and(|ts| runs_down(&cadcraft_render::style_font(ts)));
    let middle = if drawn { middle_of(laid.strokes.iter().flatten().copied(), laid.bounds.center(), 0.0, column) } else { Vec2::ZERO };
    (middle.x.is_finite() && middle.y.is_finite()).then(|| (m.insert.xy() + middle.rotate(m.rotation), by))
}

fn turn_text(d: &Drawing, t: &mut Text, facing: Facing) -> bool {
    let Some((middle, by)) = text_turn(d, t, facing) else { return false };
    let rot = frame(d, t).rot;
    let mut k = EntityKind::Text(t.clone());
    k.transform(&Mat3::rotate_about(middle, by));
    if let EntityKind::Text(new) = k {
        // A text between two points is drawn along them, whatever rotation it is stored with.
        *t = Text { rotation: cadcraft_geom::norm_angle(rot + by), ..new };
    }
    true
}

fn turn_mtext(d: &Drawing, m: &mut MText, facing: Facing) -> bool {
    let Some((middle, by)) = mtext_turn(d, m, facing) else { return false };
    let mut k = EntityKind::MText(m.clone());
    k.transform(&Mat3::rotate_about(middle, by));
    if let EntityKind::MText(new) = k {
        *m = new;
    }
    true
}

/// An attribute, or an attribute definition: a multiline one is drawn as its multiline text, and
/// the single-line text it also stores turns with it.
fn turn_attrib(d: &Drawing, a: &mut Attrib, facing: Facing) -> bool {
    let Some(shown) = a.multiline_text() else { return turn_text(d, &mut a.text, facing) };
    let Some((middle, by)) = mtext_turn(d, &shown, facing) else { return false };
    let m = Mat3::rotate_about(middle, by);
    a.transform_multiline(&m);
    let mut k = EntityKind::Text(a.text.clone());
    k.transform(&m);
    if let EntityKind::Text(new) = k {
        a.text = new;
    }
    true
}

fn turn_kind(d: &Drawing, kind: &mut EntityKind, facing: Facing) -> bool {
    match kind {
        EntityKind::Text(t) => turn_text(d, t, facing),
        EntityKind::MText(m) => turn_mtext(d, m, facing),
        EntityKind::AttDef(a) => turn_attrib(d, a, facing),
        // Each of them: `any` would stop at the first that turns.
        EntityKind::Insert(i) => i.attribs.iter_mut().filter_map(|a| turn_attrib(d, a, facing).then_some(())).count() > 0,
        _ => false,
    }
}

fn apply(s: &mut Session, hs: Vec<Handle>, facing: Facing) -> Result<Value> {
    let (free, left_out) = LeftOut::split(s, hs)?;
    let d = s.doc()?;
    let mut edits = Vec::new();
    for h in &free {
        let Some(e) = d.entity(*h) else { continue };
        let mut kind = e.kind.clone();
        if turn_kind(d, &mut kind, facing) {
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
    let mut r = json!({ "changed": changed, "ignored": free.len() - changed });
    left_out.add_to(&mut r, changed);
    Ok(r)
}

fn readable(s: &Session) -> Facing {
    Facing::Readable(s.input_ucs().rotation())
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let facing = match p.get("angle") {
        None | Some(Value::Null) => readable(s),
        Some(v) => match v.as_f64().filter(|a| a.is_finite()) {
            Some(a) => Facing::Along(a.to_radians()),
            None => return Err(bad("torient", "`angle` must be a number of degrees")),
        },
    };
    let hs = targets(s, p)?;
    apply(s, hs, facing)
}

const READABLE: &str = "Most readable";

#[derive(Default)]
struct OrientM {
    sel: SelectPhase,
    picked: Option<Vec<Handle>>,
    /// The first of two points that show the angle.
    from: Option<Vec2>,
}

impl Interactive for OrientM {
    fn name(&self) -> &'static str {
        "TORIENT"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        self.picked = self.sel.done.then(|| self.sel.picked.clone());
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match (&self.picked, self.from) {
            (None, _) => self.sel.prompt(),
            (Some(_), None) => Prompt::new("Specify new angle for the text", Accept::POINT_OR_NUMBER).kw(&[READABLE]).default(READABLE),
            (Some(_), Some(p)) => Prompt::new("Specify second point", Accept::POINT).base(p),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        let Some(hs) = self.picked.clone() else {
            match self.sel.feed(s, &i)? {
                SelOutcome::More => {}
                SelOutcome::Empty => return Ok(Step::Done),
                SelOutcome::Done(hs) => self.picked = Some(hs),
            }
            return Ok(Step::Continue);
        };
        let facing = match (i, self.from) {
            (Input::Point(p), None) => {
                self.from = Some(p);
                return Ok(Step::Continue);
            }
            (Input::Point(p), Some(from)) if p.dist(from) > 0.0 => Facing::Along(from.angle_to(p)),
            (Input::Enter | Input::Keyword(_), None) => readable(s),
            (Input::Text(t), None) => match s.angle_settings().direction(&t) {
                Some(a) => Facing::Along(a),
                None => {
                    s.echo("Requires an angle.");
                    return Ok(Step::Continue);
                }
            },
            _ => return Ok(Step::Continue),
        };
        let r = apply(s, hs, facing)?;
        match r["changed"].as_u64() {
            Some(1) => s.echo("1 object changed."),
            Some(n) if n > 0 => s.echo(format!("{n} objects changed.")),
            _ => s.echo("TORIENT: no text objects changed."),
        }
        if let Some(m) = r["message"].as_str() {
            s.echo(m.to_string());
        }
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }
}
