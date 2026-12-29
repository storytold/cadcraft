//! MVIEW New: a viewport that shows a picked part of the model at an exact scale. It is as large on
//! the sheet as that part is at that scale, so it shows that part and nothing more, and it is
//! locked, so zooming inside it can't change the scale.

use cadcraft_doc::{Drawing, EntityKind, Handle, Space, Viewport, same_factor};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

use super::super::helpers::{lwpoly, rect_vertices};
use super::super::{bad, point_value};
use super::viewports::{new_vp_frozen, next_viewport_id};
use super::{NewLayoutAreaM, parse_scale, printable, target_layout, window_param};
use crate::{Accept, EngineError, Input, Prompt, Result, Session, Step};

const CMD: &str = "mview";
/// The sides, in paper units, a viewport may have.
const SIDES: std::ops::RangeInclusive<f64> = 1e-6..=1e7;

/// The scales of the drawing's list with their paper units per model unit.
fn listed(d: &Drawing) -> impl Iterator<Item = (&str, f64)> {
    d.scales.iter().filter(|s| s.is_valid()).map(|s| (s.name.as_str(), 1.0 / s.factor()))
}

/// A scale from JSON or typed text: a name from the drawing's list, or what `viewport.set` takes.
fn scale_value(d: &Drawing, v: &Value) -> Option<f64> {
    let named = v.as_str().and_then(|t| listed(d).find(|(n, _)| n.eq_ignore_ascii_case(t.trim())));
    named.map(|(_, s)| s).or_else(|| parse_scale(v))
}

/// How a scale reads: its name in the drawing's list, else a ratio such as `1:200`.
pub(super) fn scale_name(d: &Drawing, scale: f64) -> String {
    if let Some((n, _)) = listed(d).find(|(_, s)| same_factor(*s, scale)) {
        return n.to_string();
    }
    if scale >= 1.0 { format!("{}:1", decimal(scale)) } else { format!("1:{}", decimal(1.0 / scale)) }
}

/// A number with at most four decimals.
pub(super) fn decimal(v: f64) -> String {
    format!("{v:.4}").trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The size on the sheet of the model area `area` at `scale`, when a viewport can have it.
fn paper_size(area: Bounds2, scale: f64) -> Result<Vec2> {
    let size = Vec2::new(area.width(), area.height()) * scale;
    if SIDES.contains(&size.x) && SIDES.contains(&size.y) {
        Ok(size)
    } else {
        Err(bad(CMD, "the viewport would be too small or too large at that scale"))
    }
}

/// Whether a viewport of `size` is no larger than `sheet`.
fn fits(sheet: Bounds2, size: Vec2) -> bool {
    let slack = 1.0 + 1e-9;
    size.x <= sheet.width() * slack && size.y <= sheet.height() * slack
}

/// The largest scale at which `area` [`fits`] on `sheet`: one of the drawing's list, and
/// when none of those is small enough, 1:1, 1:2, 1:5, 1:10, 1:20 and so on.
fn fitting_scale(d: &Drawing, area: Bounds2, sheet: Bounds2) -> f64 {
    let small_enough = |scale: &f64| fits(sheet, Vec2::new(area.width(), area.height()) * *scale);
    let round = || (0..=12).flat_map(|e| [1.0, 2.0, 5.0].map(|n| 1.0 / (n * 10f64.powi(e)))).find(small_enough);
    listed(d).map(|(_, s)| s).filter(small_enough).reduce(f64::max).or_else(round).unwrap_or(1.0)
}

/// MVIEW New: `{window, scale? (default: the largest at which the window fits on the sheet), at?
/// (default: the middle of the printable area), locked? (default true), layout?}`.
pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let space = target_layout(s, CMD, p)?;
    let Space::Paper(layout) = &space else { return Err(bad(CMD, "not a layout")) };
    let sheet = printable(s, layout)?;
    let area = window_param(p, CMD)?.ok_or_else(|| bad(CMD, "`window` ([[x1, y1], [x2, y2]], the model area to show) is required"))?;
    let d = s.doc()?;
    let scale = match given("scale") {
        Some(v) => scale_value(d, v).ok_or_else(|| bad(CMD, "`scale` must be a positive number, \"a:b\" or a name from the scale list"))?,
        None => fitting_scale(d, area, sheet),
    };
    let at = match given("at") {
        Some(v) => point_value(v).filter(|p| p.is_finite()).ok_or_else(|| bad(CMD, "`at` must be [x, y]"))?,
        None => sheet.center(),
    };
    let locked = match given("locked") {
        Some(v) => v.as_bool().ok_or_else(|| bad(CMD, "`locked` must be true or false"))?,
        None => true,
    };
    let size = paper_size(area, scale)?;
    let vp = Viewport {
        center: at.to3(0.0),
        width: size.x,
        height: size.y,
        view_center: area.center(),
        view_height: area.height(),
        id: next_viewport_id(d),
        frozen_layers: new_vp_frozen(d),
        locked,
        ..Viewport::default()
    };
    let name = scale_name(d, scale);
    let common = s.current_common();
    let h = s.doc_mut()?.add(&space, common, EntityKind::Viewport(vp))?;
    Ok(json!({
        "viewports": [h.hex()],
        "scale": scale,
        "scaleName": name,
        "width": size.x,
        "height": size.y,
        "locked": locked,
        "onSheet": sheet.expand(1e-9 * (1.0 + size.x.max(size.y))).contains_box(&Bounds2::new(at - size * 0.5, at + size * 0.5)),
    }))
}

/// What the typed MVIEW New asks for next.
#[derive(Clone, Copy, Debug)]
enum Ask {
    /// The model area, in the Model tab.
    First,
    Opposite(Vec2),
    /// Back in the layout: where the viewport goes, or another scale.
    Place(Bounds2, f64),
    Scale(Bounds2, f64),
}

/// The New option of the MVIEW prompts.
#[derive(Clone, Debug)]
pub(super) struct NewViewport {
    /// The layout the viewport goes to.
    layout: Space,
    /// The stay in the tab this shows ([`Session::pick_space`]): another one ends the command.
    shown: Option<(u64, u64, Space, Option<Handle>, u64)>,
    ask: Ask,
}

impl NewViewport {
    /// Shows the Model tab, where the area is picked and can be zoomed and panned to first.
    pub fn start(s: &mut Session) -> Result<Self> {
        // The Model tab may have been shown since MVIEW began.
        let layout = target_layout(s, CMD, &Value::Null)?;
        NewLayoutAreaM::show(s, &Space::Model)?;
        Ok(NewViewport { layout, shown: s.pick_space(), ask: Ask::First })
    }

    pub fn prompt(&self, s: &Session) -> Prompt {
        match self.ask {
            Ask::First => Prompt::new("Specify first corner of the model area to show in the viewport", Accept::POINT),
            Ask::Opposite(a) => Prompt::new("Specify opposite corner", Accept::POINT).corner(a),
            Ask::Place(..) => Prompt::new("Specify center of the viewport", Accept::POINT).kw(&["Scale", "Middle"]).default("Middle"),
            Ask::Scale(_, scale) => {
                let now = s.try_doc().map(|d| scale_name(d, scale)).unwrap_or_default();
                Prompt::new("Enter viewport scale", Accept::TEXT).kw(&["?"]).default(now)
            }
        }
    }

    /// Asks for the place of a viewport that shows `area` at `scale`, saying how large it is, or for
    /// another scale when no viewport can have that size.
    fn place(&mut self, s: &mut Session, area: Bounds2, scale: f64) -> Result<Step> {
        let size = match paper_size(area, scale) {
            Ok(size) => size,
            Err(e) => {
                s.echo(e.to_string());
                self.ask = Ask::Scale(area, scale);
                return Ok(Step::Continue);
            }
        };
        let sheet = self.sheet(s)?;
        let fit = if fits(sheet.printable, size) { "fits" } else { "does not fit" };
        // The sheet is in millimetres or inches, whatever units the drawing shows lengths in.
        let unit = if sheet.unit_mm == 1.0 { "mm" } else { "in" };
        let line = format!(
            "Scale {}: the viewport is {} x {} {unit} and {fit} in the printable area.",
            scale_name(s.doc()?, scale),
            decimal(size.x),
            decimal(size.y)
        );
        s.echo(line);
        self.ask = Ask::Place(area, scale);
        Ok(Step::Continue)
    }

    fn sheet(&self, s: &Session) -> Result<cadcraft_render::Sheet> {
        let layout = self.layout.layout().unwrap_or_default();
        cadcraft_render::sheet(s.doc()?, layout).ok_or_else(|| bad(CMD, format!("no layout `{layout}`")))
    }

    pub fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        // A tab shown meanwhile (a tab click, `layout.set`), even if this one is back, or a viewport
        // entered, is left alone: a point picked there would be read in the wrong space. Nor is there
        // anything to go on with once the layout is gone.
        if s.pick_space() != self.shown || self.sheet(s).is_err() {
            return Ok(Step::Cancel);
        }
        match (self.ask, i) {
            (Ask::First, Input::Point(a)) => {
                self.ask = Ask::Opposite(a);
                Ok(Step::Continue)
            }
            (Ask::Opposite(a), Input::Point(b)) => {
                // An area without width or height is an error, and the first corner is asked for again.
                self.ask = Ask::First;
                let window = json!({ "window": [[a.x, a.y], [b.x, b.y]] });
                let Some(area) = window_param(&window, CMD)? else { return Ok(Step::Continue) };
                let scale = fitting_scale(s.doc()?, area, self.sheet(s)?.printable);
                NewLayoutAreaM::show(s, &self.layout)?;
                self.shown = s.pick_space();
                self.place(s, area, scale)
            }
            (Ask::Place(area, scale), Input::Point(at)) => self.create(s, area, scale, Some(at)),
            (Ask::Place(area, scale), Input::Enter) => self.create(s, area, scale, None),
            (Ask::Place(area, scale), Input::Keyword(k) | Input::Text(k)) => match k.trim().to_ascii_lowercase().as_str() {
                "middle" | "m" => self.create(s, area, scale, None),
                "scale" | "s" => {
                    self.ask = Ask::Scale(area, scale);
                    Ok(Step::Continue)
                }
                _ => Err(EngineError::Other("Requires a point or option keyword.".into())),
            },
            (Ask::Scale(area, scale), Input::Enter) => self.place(s, area, scale),
            (Ask::Scale(area, _), Input::Keyword(t) | Input::Text(t)) if t.trim() == "?" => {
                let sheet = self.sheet(s)?.printable;
                let (fit, over): (Vec<_>, Vec<_>) =
                    listed(s.doc()?).partition(|(_, scale)| fits(sheet, Vec2::new(area.width(), area.height()) * *scale));
                let names = |v: Vec<(&str, f64)>| v.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
                let lines = [("Fits in the printable area: ", names(fit)), ("Does not fit: ", names(over))];
                for (lead, names) in lines.iter().filter(|(_, n)| !n.is_empty()) {
                    s.echo(format!("{lead}{names}"));
                }
                Ok(Step::Continue)
            }
            (Ask::Scale(area, _), Input::Keyword(t) | Input::Text(t)) => {
                let scale = scale_value(s.doc()?, &json!(t)).ok_or_else(|| EngineError::Other("Requires a scale, such as 1:50.".into()))?;
                self.place(s, area, scale)
            }
            _ => Ok(Step::Continue),
        }
    }

    fn create(&self, s: &mut Session, area: Bounds2, scale: f64, at: Option<Vec2>) -> Result<Step> {
        let (a, b) = (area.min, area.max);
        let made = run(s, &json!({ "window": [[a.x, a.y], [b.x, b.y]], "scale": scale, "at": at.map(|p| [p.x, p.y]) }))?;
        s.echo(if made["onSheet"] == true {
            "Viewport created and locked."
        } else {
            "Viewport created and locked. Part of it is outside the printable area."
        });
        Ok(Step::Done)
    }

    /// Goes back to the layout when the command is cancelled while the area is picked, unless
    /// another tab was shown meanwhile.
    pub fn cancelled(&mut self, s: &mut Session) {
        if matches!(self.ask, Ask::First | Ask::Opposite(_))
            && s.pick_space() == self.shown
            && let Err(e) = NewLayoutAreaM::show(s, &self.layout)
        {
            s.echo(e.to_string());
        }
    }

    /// The area, then the viewport at its size on the sheet, at the cursor.
    pub fn preview(&self, c: Vec2) -> Vec<EntityKind> {
        let r = match self.ask {
            Ask::Opposite(a) => Bounds2::new(a, c),
            Ask::Place(area, scale) => {
                let half = Vec2::new(area.width(), area.height()) * (scale * 0.5);
                Bounds2::new(c - half, c + half)
            }
            Ask::First | Ask::Scale(..) => return Vec::new(),
        };
        vec![lwpoly(rect_vertices(r.min, r.max), true)]
    }
}
