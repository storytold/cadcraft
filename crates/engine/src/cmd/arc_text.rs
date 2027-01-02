//! ARCTEXT: a new text along an arc, or the settings of one that is there (#5372).
//!
//! The command line gathers its answers under the keys the JSON form takes, so both go through
//! [`Source::text`] and [`apply`].

use cadcraft_doc::{Arc, ArcText, ArcTextAlign, ArcTextKept, Drawing, Entity, EntityKind, Handle, Space};
use cadcraft_geom::Vec2;
use serde_json::{Map, Value, json};

use super::curves::KW;
use super::machines::{SelOutcome, SelectPhase, number};
use super::props::{LeftOut, parse_color, set_arc_text};
use super::{CommandSpec, bad, targets};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("arctext", "Arc Text", run)
            .menu(&["Tools", "Additional Tools", "Arc Text"])
            .alias(&["atext"])
            .params(
                "{handle? (default the selection: one arc, for a new text along it, or one text along an arc, to change it), \
                 text (required for a new one), justify?: fit (default) | left | right | center, side?: convex (default, outside the arc) | concave, \
                 direction?: outward (default, where the letter tops point) | inward, reversed?, style? (default TEXTSTYLE), \
                 font? (its own font in place of the style's; \"\" for the style's), bigFont? (beside a font of its own), height? (default the style's, else TEXTSIZE), widthFactor?, \
                 letterSpacing? (not used by fit), arcOffset? (gap between the arc and the letters; default half the height), \
                 leftOffset? (fit and left), rightOffset? (fit and right), bold?, italic?, underline?, color?} \
                 → {handle, created, changed, unused? (settings kept that this justification doesn't use), ignored? (keys it doesn't take)}",
            )
            .interactive(|_| Ok(Box::new(ArcTextM::default()))),
    ]
}

/// The settings the command takes, besides `color`, and what each must be.
const SETTINGS: &[(&str, &str)] = &[
    ("text", "text"),
    ("style", "the name of a text style"),
    ("font", "the name of a font"),
    ("bigFont", "the name of a big font, for a text with a font of its own"),
    ("height", "a positive number"),
    ("widthFactor", "a positive number"),
    ("letterSpacing", "a number"),
    ("justify", "fit, left, right or center"),
    ("side", "convex or concave"),
    ("direction", "outward or inward"),
    ("reversed", "true or false"),
    ("bold", "true or false"),
    ("italic", "true or false"),
    ("underline", "true or false"),
    ("arcOffset", "a number"),
    ("leftOffset", "a number"),
    ("rightOffset", "a number"),
];

/// What the command was given to work on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    /// A new text along this arc.
    Arc(Handle),
    /// This text along an arc.
    Text(Handle),
}

impl Source {
    /// `h` as something to work on, or why it isn't.
    fn of(s: &Session, h: Handle) -> Result<Source> {
        let d = s.doc()?;
        let e = d.entity(h).ok_or(cadcraft_doc::DocError::NoEntity(h))?;
        match &e.kind {
            EntityKind::Arc(_) => Ok(Source::Arc(h)),
            EntityKind::ArcText(_) => LeftOut::refuse(s, h).map(|()| Source::Text(h)),
            EntityKind::Circle(_) => Err(other("A circle has no ends for the text to run between. Select an arc.")),
            EntityKind::LwPolyline(_) => Err(other("Select an arc. A polyline has to be exploded into arcs first.")),
            _ => Err(other("Object selected is not an arc or a text along an arc.")),
        }
    }

    /// The text with the settings `p`, or which of them can't be.
    fn text(self, d: &Drawing, p: &Value) -> std::result::Result<ArcText, String> {
        let given = |k: &str| p.get(k).filter(|v| !v.is_null());
        let style = match given("style").and_then(Value::as_str) {
            Some(n) => Some(d.text_style(n).map(|t| t.name.clone()).ok_or_else(|| format!("no text style \"{n}\""))?),
            None => None,
        };
        let kind = |h| d.entity(h).map(|e| &e.kind);
        let mut t = match self {
            Source::Arc(h) => match kind(h) {
                Some(EntityKind::Arc(a)) => fresh(d, h, a, style.clone(), given("height").and_then(Value::as_f64)),
                _ => return Err("the arc is gone".into()),
            },
            Source::Text(h) => match kind(h) {
                Some(EntityKind::ArcText(t)) => t.clone(),
                _ => return Err("the text is gone".into()),
            },
        };
        // Not the keys of `properties.set` that move the arc.
        let settings = SETTINGS.iter().filter_map(|(k, _)| Some(((*k).to_string(), given(k)?.clone()))).collect();
        let taken = set_arc_text(&mut t, &Value::Object(settings), style.as_deref());
        match SETTINGS.iter().find(|(k, _)| given(k).is_some() && !taken.contains(k)) {
            Some((k, what)) => Err(format!("`{k}` must be {what}")),
            None => Ok(t),
        }
    }
}

/// A new text along the arc `a`, sized by its style as TEXT's.
fn fresh(d: &Drawing, arc: Handle, a: &Arc, style: Option<String>, height: Option<f64>) -> ArcText {
    let style = style.unwrap_or_else(|| d.header.str("TEXTSTYLE", "Standard"));
    let real = |v: &f64| v.is_finite() && *v > 0.0;
    let width_factor = d.text_style(&style).map(|t| t.width_factor).filter(real).unwrap_or(1.0);
    let height = height
        .filter(real)
        .or_else(|| super::draw::fixed_height(d, &style))
        .unwrap_or_else(|| Some(d.header.f64("TEXTSIZE", 0.2)).filter(real).unwrap_or(0.2));
    ArcText {
        center: a.center,
        radius: a.radius,
        start: a.start,
        end: a.end,
        value: String::new(),
        height,
        width_factor,
        spacing: 0.0,
        // Our own choice: enough for a `g` or an underline not to touch the arc.
        offset: height / 2.0,
        left_offset: 0.0,
        right_offset: 0.0,
        align: ArcTextAlign::Fit,
        concave: false,
        inward: false,
        reversed: false,
        style,
        font: String::new(),
        big_font: String::new(),
        bold: false,
        italic: false,
        underline: false,
        arc: Some(arc),
        kept: ArcTextKept::default(),
    }
}

/// Why `t` would show nothing, if it wouldn't.
fn hidden(d: &Drawing, t: &ArcText) -> Option<&'static str> {
    if t.value.trim().is_empty() {
        Some("The text is empty.")
    } else if cadcraft_render::arc_text_in(d, t).letters.is_empty() {
        Some("There is no room for the letters inside the arc: make the height or the offset smaller, or put the text outside.")
    } else {
        None
    }
}

/// Whether the justification of `t` uses the setting `key`.
fn uses(t: &ArcText, key: &str) -> bool {
    match key {
        "letterSpacing" => t.align != ArcTextAlign::Fit,
        "leftOffset" => t.align.uses_left_offset(),
        "rightOffset" => t.align.uses_right_offset(),
        _ => true,
    }
}

/// Make the new text or change the one there. Nothing is changed when `p` can't be followed.
fn apply(s: &mut Session, from: Source, p: &Value) -> Result<Value> {
    if let Source::Text(h) = from {
        // Its layer may have been locked since the prompts began.
        LeftOut::refuse(s, h)?;
    }
    let color = match p.get("color").filter(|v| !v.is_null()) {
        Some(v) => Some(parse_color(v).ok_or_else(|| bad("arctext", "`color` must be a colour name, a number or r,g,b"))?),
        None => None,
    };
    let d = s.doc()?;
    let t = from.text(d, p).map_err(|why| bad("arctext", why))?;
    if let Some(why) = hidden(d, &t) {
        return Err(other(why));
    }
    let unused: Vec<&str> =
        SETTINGS.iter().map(|(k, _)| *k).filter(|k| p.get(k).and_then(Value::as_f64).is_some_and(|v| v != 0.0) && !uses(&t, k)).collect();
    let (h, created, changed) = match from {
        Source::Arc(arc) => {
            let space = d.space_of(arc).unwrap_or(Space::Model);
            let h = s.add_entity_in(EntityKind::ArcText(t), &space)?;
            if let Some(c) = color {
                s.doc_mut()?.modify_entity(h, |e| e.common.color = c)?;
            }
            (h, true, true)
        }
        Source::Text(h) => {
            let was = d.entity(h).ok_or(cadcraft_doc::DocError::NoEntity(h))?;
            let color = color.unwrap_or(was.common.color);
            let kind = EntityKind::ArcText(t);
            // Only then: `doc_mut` records an undo step.
            let changed = was.kind != kind || was.common.color != color;
            if changed {
                s.doc_mut()?.modify_entity(h, |e| {
                    e.kind = kind;
                    e.common.color = color;
                })?;
            }
            (h, false, changed)
        }
    };
    let mut r = json!({ "handle": h.hex(), "created": created, "changed": changed });
    let known = |k: &str| matches!(k, "handle" | "handles" | "color") || SETTINGS.iter().any(|(s, _)| *s == k);
    let ignored: Vec<&String> = p.as_object().map(|o| o.keys().filter(|k| !known(k)).collect()).unwrap_or_default();
    if !unused.is_empty() {
        r["unused"] = json!(unused);
    }
    if !ignored.is_empty() {
        r["ignored"] = json!(ignored);
    }
    Ok(r)
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let [h] = hs.as_slice() else {
        return Err(bad("arctext", "give one arc, or one text along an arc"));
    };
    let from = Source::of(s, *h)?;
    if matches!(from, Source::Arc(_)) && p.get("text").is_none_or(Value::is_null) {
        return Err(bad("arctext", "`text` is required for a new text"));
    }
    apply(s, from, p)
}

fn other(why: &str) -> EngineError {
    EngineError::Other(why.into())
}

/// The options asked for by name: the keyword, the setting, and its question.
const OPTIONS: &[(&str, &str, &str)] = &[
    ("Text", "text", "Enter text"),
    ("Justify", "justify", "Enter justification"),
    ("SIde", "side", "Which side of the arc?"),
    ("Direction", "direction", "Where do the letter tops point?"),
    ("REversed", "reversed", "Reverse the order of the letters?"),
    ("STyle", "style", "Enter style name"),
    ("Font", "font", "Enter font name, or . for the style's font"),
    ("Height", "height", "Specify height"),
    ("Width", "widthFactor", "Specify width factor"),
    ("SPacing", "letterSpacing", "Specify space between letters"),
    ("Offset", "arcOffset", "Specify offset from the arc"),
    ("LeftOffset", "leftOffset", "Specify offset from the left end"),
    ("RightOffset", "rightOffset", "Specify offset from the right end"),
    ("Bold", "bold", "Bold letters?"),
    ("Italic", "italic", "Italic letters?"),
    ("Underline", "underline", "Underline the text?"),
    ("Color", "color", "New color"),
];

/// The words the settings with a choice are answered with, and what each stands for.
fn choices(key: &str) -> Option<&'static [(&'static str, &'static str)]> {
    match key {
        "justify" => Some(&[("Fit", "fit"), ("Left", "left"), ("Right", "right"), ("Center", "center")]),
        "side" => Some(&[("Outside", "convex"), ("Inside", "concave")]),
        "direction" => Some(&[("Outward", "outward"), ("Inward", "inward")]),
        _ => None,
    }
}

const YES_NO: &[&str] = &["Yes", "No"];

#[derive(Default)]
struct ArcTextM {
    from: Option<Source>,
    /// The answers so far, under the keys of the JSON form.
    given: Map<String, Value>,
    /// The setting being asked for: a row of [`OPTIONS`].
    ask: Option<&'static (&'static str, &'static str, &'static str)>,
}

impl ArcTextM {
    fn params(&self) -> Value {
        Value::Object(self.given.clone())
    }

    /// The text as it would be made now.
    fn text(&self, s: &Session) -> Option<ArcText> {
        self.from?.text(s.doc().ok()?, &self.params()).ok()
    }

    /// Take the first of `hs` the command can work on, or say why there is none.
    fn take(&mut self, s: &mut Session, hs: &[Handle]) {
        let mut why = None;
        for h in hs {
            match Source::of(s, *h) {
                Ok(from) => {
                    self.from = Some(from);
                    // A new text has no words yet; one that is there has everything.
                    self.ask = if matches!(from, Source::Arc(_)) { OPTIONS.first() } else { None };
                    return;
                }
                Err(e) => why = why.or(Some(e)),
            }
        }
        if let Some(e) = why {
            s.refuse(e.to_string());
        }
        s.set_selection(Vec::new());
    }

    /// Set `key`, unless the text can't have that value: then say why and ask again.
    fn set(&mut self, s: &mut Session, key: &str, v: Value) -> Result<()> {
        let Some(from) = self.from else { return Ok(()) };
        let mut given = self.given.clone();
        // A style brings its own font.
        if key == "style" {
            given.remove("font");
        }
        given.insert(key.to_string(), v);
        let tried = Value::Object(given);
        let bad_color = key == "color" && tried.get(key).and_then(parse_color).is_none();
        match from.text(s.doc()?, &tried) {
            _ if bad_color => s.refuse("Requires a color name, a number from 0 to 256 or Red,Green,Blue."),
            Err(_) if key == "style" => s.refuse(format!("Cannot find text style \"{}\".", tried[key].as_str().unwrap_or_default())),
            Err(why) => s.refuse(SETTINGS.iter().find(|(k, _)| *k == key).map_or(why, |(_, what)| format!("Requires {what}."))),
            Ok(_) => {
                if let Value::Object(given) = tried {
                    self.given = given;
                }
                self.ask = None;
            }
        }
        Ok(())
    }

    /// The answer `word` to the question for `key`, as the value of the JSON form.
    fn answer(key: &str, word: &str) -> std::result::Result<Value, &'static str> {
        if let Some(list) = choices(key) {
            let found = list.iter().find(|(w, _)| w.eq_ignore_ascii_case(word.trim()));
            return found.map(|(_, v)| json!(v)).ok_or("Invalid option keyword.");
        }
        match key {
            "reversed" | "bold" | "italic" | "underline" => match word.trim().to_ascii_lowercase().as_str() {
                "yes" | "y" => Ok(json!(true)),
                "no" | "n" => Ok(json!(false)),
                _ => Err("Yes or No, please."),
            },
            "height" | "widthFactor" | "letterSpacing" | "arcOffset" | "leftOffset" | "rightOffset" => {
                number(word).filter(|v| v.is_finite()).map(|v| json!(v)).ok_or("Requires a number.")
            }
            "font" if word.trim() == "." => Ok(json!("")),
            _ => Ok(json!(word)),
        }
    }

    /// What the setting `key` is now, as its question shows it.
    fn current(&self, s: &Session, key: &str) -> String {
        if key == "color" {
            let set = self.given.get(key).and_then(parse_color);
            let c = set.or_else(|| Some(self.common(s)?.color)).unwrap_or_default();
            return c.name().to_ascii_uppercase();
        }
        let Some(t) = self.text(s) else { return String::new() };
        let size = |v: f64| format!("{v:.4}");
        let yes = |on: bool| if on { "Yes" } else { "No" }.to_string();
        match key {
            "text" => t.value,
            "justify" => match t.align {
                ArcTextAlign::Fit => "Fit",
                ArcTextAlign::Left => "Left",
                ArcTextAlign::Right => "Right",
                ArcTextAlign::Center => "Center",
            }
            .to_string(),
            "side" => if t.concave { "Inside" } else { "Outside" }.to_string(),
            "direction" => if t.inward { "Inward" } else { "Outward" }.to_string(),
            "reversed" => yes(t.reversed),
            "bold" => yes(t.bold),
            "italic" => yes(t.italic),
            "underline" => yes(t.underline),
            "style" => t.style,
            "font" => {
                if t.font.is_empty() {
                    ".".to_string()
                } else {
                    t.font
                }
            }
            "height" => size(t.height),
            "widthFactor" => size(t.width_factor),
            "letterSpacing" => size(t.spacing),
            "arcOffset" => size(t.offset),
            "leftOffset" => size(t.left_offset),
            "rightOffset" => size(t.right_offset),
            _ => String::new(),
        }
    }

    /// The layer, colour and so on the text has or will have.
    fn common(&self, s: &Session) -> Option<cadcraft_doc::Common> {
        match self.from? {
            Source::Arc(_) => {
                let mut c = s.current_common();
                c.color = s.current_color();
                Some(c)
            }
            Source::Text(h) => s.doc().ok()?.entity(h).map(|e| e.common.clone()),
        }
    }

    /// Enter at the options: make the text, or keep asking when it would show nothing.
    fn finish(&self, s: &mut Session) -> Result<Step> {
        let Some(from) = self.from else { return Ok(Step::Done) };
        if let Some(why) = self.text(s).and_then(|t| hidden(s.doc().ok()?, &t)) {
            s.refuse(why);
            return Ok(Step::Continue);
        }
        apply(s, from, &self.params())?;
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }
}

impl Interactive for ArcTextM {
    fn name(&self) -> &'static str {
        "ARCTEXT"
    }
    fn holds_object(&self) -> bool {
        true
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let pre = SelectPhase::begin(s);
        if pre.done {
            self.take(s, &pre.picked);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        if self.from.is_none() {
            return Prompt::new("Select an arc or a text along an arc", Accept::SELECT);
        }
        let Some((_, key, question)) = self.ask else {
            let t = self.text(s);
            let on = |key: &str| t.as_ref().is_none_or(|t| uses(t, key));
            let mut words: Vec<&str> = OPTIONS.iter().filter(|(_, key, _)| on(key)).map(|(w, ..)| *w).collect();
            words.push("eXit");
            return Prompt::new("Enter an option", KW).kw(&words).default("eXit");
        };
        let now = self.current(s, key);
        if let Some(list) = choices(key) {
            return Prompt::new(*question, KW).kw(&list.iter().map(|(w, _)| *w).collect::<Vec<_>>()).default(now);
        }
        let p = match *key {
            "reversed" | "bold" | "italic" | "underline" => Prompt::new(*question, KW).kw(YES_NO),
            "text" | "style" | "font" | "color" => Prompt::new(*question, Accept::TEXT),
            _ => Prompt::new(*question, Accept::NUMBER),
        };
        if now.is_empty() { p } else { p.default(now) }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        if self.from.is_none() {
            return match SelectPhase::single().feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => Ok(Step::Done),
                SelOutcome::Done(hs) => {
                    self.take(s, &hs);
                    Ok(Step::Continue)
                }
            };
        }
        let word = match i {
            Input::Keyword(w) | Input::Text(w) => w,
            Input::Enter => String::new(),
            _ => return Ok(Step::Continue),
        };
        let blank = word.trim().is_empty();
        let Some((_, key, _)) = self.ask else {
            if blank || word == "eXit" {
                return self.finish(s);
            }
            self.ask = OPTIONS.iter().find(|(w, ..)| *w == word);
            if self.ask.is_none() {
                s.refuse("Invalid option keyword.");
            }
            return Ok(Step::Continue);
        };
        if blank {
            // Enter keeps what is there. A new text without words is none.
            let nothing = self.text(s).is_none_or(|t| t.value.trim().is_empty());
            self.ask = None;
            if nothing && matches!(self.from, Some(Source::Arc(_))) {
                // The arc was picked for the text, not for the next command.
                s.set_selection(Vec::new());
                return Ok(Step::Done);
            }
            return Ok(Step::Continue);
        }
        match Self::answer(key, &word) {
            Ok(v) => self.set(s, key, v)?,
            Err(why) => s.refuse(why),
        }
        Ok(Step::Continue)
    }
    fn preview_objects(&self, s: &Session, _cursor: Vec2) -> Vec<Entity> {
        let (Some(t), Some(mut common)) = (self.text(s), self.common(s)) else { return Vec::new() };
        if let Some(c) = self.given.get("color").and_then(parse_color) {
            common.color = c;
        }
        vec![Entity { handle: Handle(0), common, kind: EntityKind::ArcText(t) }]
    }
}
