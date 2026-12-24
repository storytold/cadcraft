use super::{
    Accept, EntityKind, HAlign, Input, Interactive, MText, PolyVertex, Prompt, Result, Session, Step, Text, VAlign, Value, Vec2, added, bad, bool_or,
    f64_or, lwpoly, number, point_req, str_param, v3,
};

/// Justification code → (halign, valign).
pub(crate) fn justify(j: &str) -> Option<(HAlign, VAlign)> {
    Some(match j.to_ascii_uppercase().as_str() {
        "L" | "LEFT" => (HAlign::Left, VAlign::Baseline),
        "C" | "CENTER" => (HAlign::Center, VAlign::Baseline),
        "R" | "RIGHT" => (HAlign::Right, VAlign::Baseline),
        "A" | "ALIGN" => (HAlign::Aligned, VAlign::Baseline),
        "M" | "MIDDLE" => (HAlign::Middle, VAlign::Baseline),
        "F" | "FIT" => (HAlign::Fit, VAlign::Baseline),
        "TL" => (HAlign::Left, VAlign::Top),
        "TC" => (HAlign::Center, VAlign::Top),
        "TR" => (HAlign::Right, VAlign::Top),
        "ML" => (HAlign::Left, VAlign::Middle),
        "MC" => (HAlign::Center, VAlign::Middle),
        "MR" => (HAlign::Right, VAlign::Middle),
        "BL" => (HAlign::Left, VAlign::Bottom),
        "BC" => (HAlign::Center, VAlign::Bottom),
        "BR" => (HAlign::Right, VAlign::Bottom),
        _ => return None,
    })
}

/// The justification options TEXT offers, in prompt order.
const JUSTIFY_OPTIONS: [&str; 15] = ["Left", "Center", "Right", "Align", "Middle", "Fit", "TL", "TC", "TR", "ML", "MC", "MR", "BL", "BC", "BR"];

/// The prompt for a justification option, as TEXT and -ATTDEF ask it (Align and Fit then ask for
/// the baseline's two endpoints).
pub(crate) fn justify_prompt() -> Prompt {
    Prompt::new("Enter an option", Accept::TEXT).kw(&JUSTIFY_OPTIONS)
}

/// The height text style `style` fixes for its text (`None`: asked when text is placed).
pub(crate) fn fixed_height(d: &cadcraft_doc::Drawing, style: &str) -> Option<f64> {
    d.text_style(style).map(|t| t.height).filter(|h| h.is_finite() && *h > 0.0)
}

/// Aligned and fit text span the baseline between their two points (and take its angle).
pub(crate) fn spans_baseline(h: HAlign) -> bool {
    matches!(h, HAlign::Aligned | HAlign::Fit)
}

/// The width of `s` in text style `style`'s font as the text is drawn: with the style's big font
/// and vertical flag ([`cadcraft_render::style_font`]); the stroke font without a style.
pub(crate) fn styled_width(style: Option<&cadcraft_doc::TextStyle>, s: &str, height: f64, width_factor: f64) -> f64 {
    let font = style.map_or_else(|| cadcraft_fonts::TextFont::resolve(""), cadcraft_render::style_font);
    cadcraft_fonts::text_width(&font, s, height, width_factor)
}

/// The second baseline point that keeps aligned or fit text `s`, started at `at` along
/// `rotation`, at its own size: its width away. Never `at` itself, which would lose the text's
/// direction (an empty text gets one height).
pub(crate) fn baseline_end(style: Option<&cadcraft_doc::TextStyle>, s: &str, height: f64, width_factor: f64, at: Vec2, rotation: f64) -> Vec2 {
    let w = styled_width(style, s, height, width_factor);
    let w = if w.is_finite() && w > 1e-9 { w } else { height.max(1e-6) };
    at + Vec2::from_angle(rotation) * w
}

/// TEXT in `style`, which gives it its width factor and obliquing angle, as AutoCAD's new text
/// takes them from its style (later style changes don't change them). Backwards and upside down
/// come from the same style, as AutoCAD's do.
pub(crate) fn make_text(s: &Session, style: &str, at: Vec2, value: &str, height: f64, rotation: f64, j: (HAlign, VAlign)) -> EntityKind {
    let st = s.try_doc().and_then(|d| d.text_style(style));
    // Each field is checked on its own, so a bad value read from a file doesn't drop a good one.
    let width_factor = st.map(|t| t.width_factor).filter(|w| w.is_finite() && *w > 0.0).unwrap_or(1.0);
    let oblique = st.map(|t| t.oblique).filter(|o| o.is_finite()).unwrap_or(0.0);
    let (backwards, upside_down) = st.map_or((false, false), |t| (t.backwards, t.upside_down));
    let (h, v) = j;
    let left = h == HAlign::Left && v == VAlign::Baseline;
    EntityKind::Text(Text {
        insert: v3(at),
        align_pt: if left { None } else { Some(v3(at)) },
        height,
        value: value.into(),
        rotation,
        width_factor,
        oblique,
        style: style.to_string(),
        halign: h,
        valign: v,
        backwards,
        upside_down,
    })
}

/// A `style` parameter: the drawing's style of that name, else the current style.
fn style_param(s: &Session, cmd: &str, p: &Value) -> Result<String> {
    let d = s.doc()?;
    match str_param(p, "style") {
        Some(n) => d.text_style(n).map(|t| t.name.clone()).ok_or_else(|| bad(cmd, format!("no text style \"{n}\""))),
        None => Ok(d.header.str("TEXTSTYLE", "Standard")),
    }
}

pub(super) fn run_text(s: &mut Session, p: &Value) -> Result<Value> {
    let at = point_req("text", p, "at")?;
    let text = str_param(p, "text").ok_or_else(|| bad("text", "`text` is required"))?;
    let style = style_param(s, "text", p)?;
    let d = s.doc()?;
    let height = f64_or(p, "height", fixed_height(d, &style).unwrap_or_else(|| d.header.f64("TEXTSIZE", 0.2)));
    if !(height > 0.0 && height.is_finite()) {
        return Err(bad("text", "height must be positive"));
    }
    let j = justify(str_param(p, "justify").unwrap_or("L")).ok_or_else(|| bad("text", "unknown justification"))?;
    let k = make_text(s, &style, at, text, height, f64_or(p, "rotation", 0.0).to_radians(), j);
    added(s.add_entity(k)?)
}

pub(super) fn run_mtext(s: &mut Session, p: &Value) -> Result<Value> {
    let at = point_req("mtext", p, "at")?;
    let text = str_param(p, "text").ok_or_else(|| bad("mtext", "`text` is required"))?;
    let style = style_param(s, "mtext", p)?;
    let d = s.doc()?;
    let height = f64_or(p, "height", fixed_height(d, &style).unwrap_or_else(|| d.header.f64("TEXTSIZE", 0.2)));
    if !(height > 0.0 && height.is_finite()) {
        return Err(bad("mtext", "height must be positive"));
    }
    let attach = match str_param(p, "justify") {
        Some(j) => crate::cmd::mtext_opts::attach_code(j).ok_or_else(|| bad("mtext", "`justify` must be TL, TC, TR, ML, MC, MR, BL, BC or BR"))?,
        None => p.get("attach").and_then(Value::as_u64).unwrap_or(1).clamp(1, 9) as u8,
    };
    let width = f64_or(p, "width", 0.0).max(0.0);
    let k = EntityKind::MText(MText {
        insert: v3(at),
        height,
        width,
        attach,
        rotation: f64_or(p, "rotation", 0.0).to_radians(),
        style,
        contents: crate::cmd::mtext_opts::json_paragraphs(p, text.replace('\n', "\\P"), height)?,
        line_spacing: f64_or(p, "lineSpacing", 1.0),
        line_spacing_exact: bool_or(p, "lineSpacingExact", false),
        columns: crate::cmd::mtext_opts::json_columns(p, height, width)?,
        background: None,
    });
    added(s.add_entity(k)?)
}

/// A question TEXT asks besides its main prompts.
#[derive(Clone, Copy, PartialEq)]
enum TextAsk {
    Justify,
    Style,
    StyleList,
}

pub(super) struct TextM {
    at: Option<Vec2>,
    height: Option<f64>,
    rotation: Option<f64>,
    justify: (HAlign, VAlign),
    ask: Option<TextAsk>,
    line: usize,
    /// The style of the text continued below (Enter at the start point); else the current one.
    style: Option<String>,
    /// Run by a LISP routine (`command`): one line of text ends the command, as AutoLISP's
    /// `command` runs TEXT; typed and in scripts each line asks for the next.
    single_line: bool,
}

impl TextM {
    pub(super) fn new(s: &Session) -> Self {
        TextM {
            at: None,
            height: None,
            rotation: None,
            justify: (HAlign::Left, VAlign::Baseline),
            ask: None,
            line: 0,
            style: None,
            single_line: s.lisp_running(),
        }
    }

    /// The style new lines are set in.
    fn style(&self, s: &Session) -> String {
        self.style.clone().unwrap_or_else(|| s.doc().map(|d| d.header.str("TEXTSTYLE", "Standard")).unwrap_or_else(|_| "Standard".into()))
    }

    /// The status line: the style, the height it fixes (else TEXTSIZE), annotative, justify.
    fn status(&self, s: &mut Session) -> Result<()> {
        let style = self.style(s);
        let d = s.doc()?;
        let anno = if d.text_style(&style).is_some_and(|st| st.annotative) { "Yes" } else { "No" };
        let height = fixed_height(d, &style).unwrap_or_else(|| d.header.f64("TEXTSIZE", 0.2));
        s.echo(format!(
            "Current text style:  \"{style}\"  Text height:  {height:.4}  Annotative:  {anno}  Justify:  {}",
            crate::properties::justify_code(self.justify.0, self.justify.1)
        ));
        Ok(())
    }

    /// Continue directly below the last TEXT in this space, with its style, height, rotation and
    /// justification, as Enter at AutoCAD's start point does. False when there is none.
    fn continue_below(&mut self, s: &Session) -> bool {
        let Ok(d) = s.doc() else { return false };
        let last = d.space(&s.space()).and_then(|st| st.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t) } else { None }).last());
        let Some(t) = last else { return false };
        // A DXF height of 0 is read as 1e-9, which draws at the style's height or TEXTSIZE: space by that
        let usable = |h: f64| h.is_finite() && h > 1e-9;
        let fixed = fixed_height(d, &t.style).unwrap_or(0.0);
        // Neither the last text's height, its style's nor TEXTSIZE can space the next line: nothing to continue
        let Some(h) = [t.height, fixed, d.header.f64("TEXTSIZE", 0.2)].into_iter().find(|h| usable(*h)) else {
            return false;
        };
        // Aligned and fit text are drawn along their two points, whatever rotation the file stored
        let two_points = match t.halign {
            HAlign::Aligned | HAlign::Fit => t.align_pt.map(|p| p.xy()).filter(|p| {
                let gap = t.insert.xy().dist(*p);
                gap.is_finite() && gap > 1e-12
            }),
            _ => None,
        };
        let stored = if t.rotation.is_finite() { t.rotation } else { 0.0 };
        let r = two_points.map(|p| t.insert.xy().angle_to(p)).filter(|r| r.is_finite()).unwrap_or(stored);
        // Aligned and fit text need two points: the next line is left-justified at the start point.
        let (j, from) = match t.halign {
            HAlign::Aligned | HAlign::Fit => ((HAlign::Left, VAlign::Baseline), t.insert.xy()),
            _ => ((t.halign, t.valign), t.justify_point()),
        };
        // Aligned text is drawn at the height its two points fit it to (which can be taller than
        // stored), so the next line is spaced by that. Fit scales width, so its height is kept.
        let h = match (t.halign, two_points) {
            (HAlign::Aligned, Some(_)) => {
                let fitted = cadcraft_render::fitted_text_entity(d, &Text { height: h, ..t.clone() }, &t.value).height;
                if usable(fitted) { fitted } else { h }
            }
            _ => h,
        };
        // `h * (5 / 3)`, not `h * 5 / 3`: a finite height near the largest float must not overflow.
        let at = from + Vec2::from_angle(r - std::f64::consts::FRAC_PI_2) * (h * (5.0 / 3.0));
        if !at.is_finite() {
            return false;
        }
        self.at = Some(at);
        self.height = Some(h);
        self.rotation = Some(r);
        self.justify = j;
        self.style = d.text_style(&t.style).map(|st| st.name.clone());
        true
    }
}

impl Interactive for TextM {
    fn name(&self) -> &'static str {
        "TEXT"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let th = s.doc().map(|d| d.header.f64("TEXTSIZE", 0.2)).unwrap_or(0.2);
        match self.ask {
            Some(TextAsk::Justify) => {
                return justify_prompt();
            }
            Some(TextAsk::Style) => return Prompt::new("Enter style name", Accept::TEXT).kw(&["?"]).default(self.style(s)),
            Some(TextAsk::StyleList) => return Prompt::new("Enter text style(s) to list", Accept::TEXT).default("*"),
            None => {}
        }
        match (self.at, self.height, self.rotation) {
            (None, _, _) => Prompt::new("Specify start point of text", Accept::POINT).kw(&["Justify", "Style"]),
            (Some(a), None, _) => {
                // An annotative style's text is sized as it measures on paper.
                let annotative = s.doc().is_ok_and(|d| d.text_style(&self.style(s)).is_some_and(|st| st.annotative));
                let ask = if annotative { "Specify paper text height" } else { "Specify height" };
                Prompt::new(ask, Accept::POINT_OR_NUMBER).default(format!("{th:.4}")).base(a).scalar()
            }
            (Some(a), Some(_), None) => Prompt::new("Specify rotation angle of text", Accept::POINT_OR_NUMBER).default("0").base(a).scalar(),
            _ => Prompt::new("Enter text", Accept::TEXT),
        }
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.status(s)?;
        Ok(Step::Continue)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let word = match &i {
            Input::Keyword(k) | Input::Text(k) => Some(k.trim().to_string()),
            _ => None,
        };
        match self.ask {
            Some(TextAsk::Justify) => {
                // Enter leaves the question with the justification as it was (as Style's does).
                let Some(code) = word.filter(|w| !w.is_empty()) else {
                    self.ask = None;
                    return Ok(Step::Continue);
                };
                // As MTEXT's: an answer that is no option is refused, and asked again.
                self.justify = justify(&code).ok_or_else(|| crate::EngineError::Other("Invalid option keyword.".into()))?;
                self.ask = None;
                return Ok(Step::Continue);
            }
            Some(TextAsk::Style) => {
                match word.as_deref() {
                    None | Some("") => self.ask = None,
                    Some("?") => self.ask = Some(TextAsk::StyleList),
                    Some(name) => {
                        let found = s.doc()?.text_style(name).map(|t| t.name.clone());
                        let name = found.ok_or_else(|| crate::EngineError::Other(format!("Cannot find text style \"{name}\".")))?;
                        // Like AutoCAD's Style option, the style becomes current.
                        s.doc_mut()?.header.set_str("TEXTSTYLE", &name);
                        self.style = None;
                        self.ask = None;
                        self.status(s)?;
                    }
                }
                return Ok(Step::Continue);
            }
            Some(TextAsk::StyleList) => {
                let pattern = word.filter(|w| !w.is_empty()).unwrap_or_else(|| "*".into());
                let d = s.doc()?;
                let lines: Vec<String> =
                    crate::cmd::textstyle_cli::styles_matching(d, &pattern).into_iter().map(crate::cmd::textstyle_cli::listing).collect();
                for l in lines {
                    s.echo(l);
                }
                self.ask = Some(TextAsk::Style);
                return Ok(Step::Continue);
            }
            None => {}
        }
        let th = s.doc()?.header.f64("TEXTSIZE", 0.2);
        match (self.at, self.height, self.rotation, i) {
            (None, _, _, Input::Keyword(k)) if k == "Justify" => self.ask = Some(TextAsk::Justify),
            (None, _, _, Input::Keyword(k)) if k == "Style" => self.ask = Some(TextAsk::Style),
            (None, _, _, Input::Point(p)) => {
                self.at = Some(p);
                // A fixed-height style isn't asked for a height.
                self.height = fixed_height(s.doc()?, &self.style(s));
            }
            (None, _, _, Input::Enter) => {
                if !self.continue_below(s) {
                    return Ok(Step::Done);
                }
            }
            (Some(_), None, _, Input::Enter) => self.height = Some(th),
            (Some(a), None, _, Input::Point(p)) => self.height = Some(a.dist(p).max(1e-9)),
            (Some(_), None, _, Input::Text(t)) => {
                let h = number(&t)
                    .filter(|h| *h > 0.0 && h.is_finite())
                    .ok_or_else(|| crate::EngineError::Other("Requires a positive height.".into()))?;
                self.height = Some(h);
                s.doc_mut()?.header.set_f64("TEXTSIZE", h);
            }
            (Some(_), Some(_), None, Input::Enter) => self.rotation = Some(0.0),
            (Some(a), Some(_), None, Input::Point(p)) => self.rotation = Some(a.angle_to(p)),
            (Some(_), Some(_), None, Input::Text(t)) => {
                self.rotation = Some(s.angle_settings().direction(&t).ok_or_else(|| crate::EngineError::Other("Requires an angle.".into()))?)
            }
            (Some(a), Some(h), Some(r), Input::Text(t)) => {
                let at = a + Vec2::from_angle(r - std::f64::consts::FRAC_PI_2) * (h * (5.0 / 3.0) * self.line as f64);
                if !at.is_finite() {
                    return Err(crate::EngineError::Other("The next line would be placed beyond the drawing's limits.".into()));
                }
                let k = make_text(s, &self.style(s), at, &t, h, r, self.justify);
                s.add_entity(k)?;
                self.line += 1;
                if self.single_line {
                    return Ok(Step::Done);
                }
            }
            (Some(_), Some(_), Some(_), Input::Enter) => return Ok(Step::Done),
            _ => {}
        }
        Ok(Step::Continue)
    }
    /// TEXT's height is the distance from the start point to the cursor; its rotation is the
    /// direction from the start point, shown as typed directions are (ANGBASE, UCS, ANGDIR).
    fn live_value(&self, s: &Session, c: Vec2) -> Option<String> {
        let a = self.at?;
        match (self.height, self.rotation) {
            (None, _) => {
                let (lu, lp) = s.try_doc().map(|d| (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4))).unwrap_or((2, 4));
                Some(crate::units::format_distance(a.dist(c), lu, lp))
            }
            (Some(_), None) => {
                let au = s.angle_settings();
                let (aunits, auprec) = s.try_doc().map(|d| (d.header.i64("AUNITS", 0), d.header.i64("AUPREC", 0))).unwrap_or((0, 0));
                Some(crate::units::format_angle(au.shown(a.angle_to(c)), aunits, auprec))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_height_and_rotation_show_live_values_from_the_start_point() {
        let mut s = Session::new();
        for t in ["text", "0,0"] {
            s.cmdline(t).unwrap();
        }
        assert_eq!(s.current_prompt().unwrap().message, "Specify height");
        let (lu, lp) = {
            let d = s.doc().unwrap();
            (d.header.i64("LUNITS", 2), d.header.i64("LUPREC", 4))
        };
        assert_eq!(s.live_value(Vec2::new(3.0, 4.0)), Some(crate::units::format_distance(5.0, lu, lp)));
        s.cmdline("2").unwrap();
        assert_eq!(s.current_prompt().unwrap().message, "Specify rotation angle of text");
        assert_eq!(s.live_value(Vec2::new(0.0, 10.0)), Some(crate::units::format_angle(std::f64::consts::FRAC_PI_2, 0, 0)));
    }
}

#[derive(Default)]
pub(super) struct MTextM {
    first: Option<Vec2>,
    second: Option<Vec2>,
    /// Paragraphs typed so far: one per input line, an empty line ends the text (as on
    /// AutoCAD's command line and in scripts).
    lines: Vec<String>,
    /// Height, justification, line spacing, rotation, style and width set by the options.
    opts: crate::cmd::mtext_opts::MTextOpts,
    /// An option asking a further question.
    ask: Option<crate::cmd::mtext_opts::MTextAsk>,
}

impl MTextM {
    /// The box is known: the opposite corner was picked or the Width option answered.
    fn boxed(&self) -> bool {
        self.second.is_some() || self.opts.width.is_some()
    }
}

impl Interactive for MTextM {
    fn name(&self) -> &'static str {
        "MTEXT"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.opts = crate::cmd::mtext_opts::MTextOpts::new(s);
        let anno = s.doc()?.text_style(&self.opts.style).is_some_and(|st| st.annotative);
        s.echo(format!(
            "Current text style:  \"{}\"  Text height:  {:.4}  Annotative:  {}",
            self.opts.style,
            self.opts.height,
            if anno { "Yes" } else { "No" }
        ));
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if let (Some(a), Some(q)) = (self.first, self.ask) {
            return q.prompt(&self.opts, a);
        }
        match self.first {
            None => Prompt::new("Specify first corner", Accept::POINT),
            Some(a) if !self.boxed() => Prompt::new("Specify opposite corner", Accept::POINT)
                .kw(&["Height", "Justify", "Line spacing", "Rotation", "Style", "Width", "Columns"])
                .corner(a),
            _ if self.lines.is_empty() => Prompt::new("Enter text (use \\P for new paragraphs)", Accept::TEXT),
            _ => Prompt::new("Enter next line of text (empty line to finish)", Accept::TEXT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let (Some(a), Some(q)) = (self.first, self.ask) {
            use crate::cmd::mtext_opts::Outcome;
            self.ask = match q.input(s, i, &mut self.opts, a)? {
                Outcome::Ask(next) => Some(next),
                Outcome::Back | Outcome::Text => None,
            };
            return Ok(Step::Continue);
        }
        match (self.first, self.boxed(), i) {
            (None, _, Input::Point(p)) => self.first = Some(p),
            (Some(_), false, Input::Point(p)) => self.second = Some(p),
            (Some(_), false, Input::Keyword(k)) => {
                self.ask = Some(
                    crate::cmd::mtext_opts::MTextAsk::from_keyword(&k).ok_or_else(|| crate::EngineError::Other("Invalid option keyword.".into()))?,
                );
            }
            (Some(_), true, Input::Text(t)) if !t.is_empty() => self.lines.push(t),
            (Some(a), true, Input::Text(_) | Input::Enter) => {
                if self.lines.is_empty() {
                    return Ok(Step::Done);
                }
                s.add_entity(EntityKind::MText(self.opts.mtext(a, self.second, self.lines.join("\\P"))))?;
                return Ok(Step::Done);
            }
            (_, _, Input::Enter) => return Ok(Step::Done),
            _ => {}
        }
        Ok(Step::Continue)
    }
    fn editing_mtext(&self) -> Option<MText> {
        let a = self.first?;
        (self.boxed() && self.ask.is_none()).then(|| self.opts.mtext(a, self.second, String::new()))
    }
    fn preview(&self, _s: &Session, c: Vec2) -> Vec<EntityKind> {
        match (self.first, self.boxed(), self.ask) {
            (Some(a), false, None) => {
                // The box, turned by the rotation about the first corner.
                let r = self.opts.rotation;
                let l = (c - a).rotate(-r);
                let corners = [Vec2::ZERO, Vec2::new(l.x, 0.0), l, Vec2::new(0.0, l.y)];
                vec![lwpoly(corners.iter().map(|q| PolyVertex::new(a + q.rotate(r))).collect(), true)]
            }
            _ => Vec::new(),
        }
    }
}
