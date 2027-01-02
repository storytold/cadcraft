use super::common::{DimText, add_dim, add_dim_on, add_measured, assoc_enabled, circle_of, dim, linear_kind, pick_at};
use super::{
    Accept, DimKind, Dimension, EngineError, EntityKind, Handle, Input, Interactive, Prim, Prompt, Result, Segment, Session, Step, Value, Vec2, bad,
    home_text_inside, json, point_req, points_param, str_param, v3,
};

pub(super) fn run_linear(s: &mut Session, p: &Value) -> Result<Value> {
    let object = p.get("object").and_then(|v| v.as_str().and_then(Handle::parse_hex).or_else(|| v.as_u64().map(Handle)));
    let (a, b) = match object {
        Some(h) => object_extent(s, h).ok_or_else(|| bad("dimlinear", "`object` must be a line, arc, circle or polyline segment"))?,
        None => (point_req("dimlinear", p, "p1")?, point_req("dimlinear", p, "p2")?),
    };
    let at = point_req("dimlinear", p, "at")?;
    let rot = p.get("rotation").and_then(Value::as_f64).map(f64::to_radians);
    let k = dim(s, linear_kind(a, b, at, rot, false, 0.0), at, a, b, Vec2::ZERO, str_param(p, "text").unwrap_or(""));
    let h = match object {
        Some(o) => add_dim_on(s, k, o)?,
        None => add_dim(s, k)?,
    };
    Ok(json!({ "handle": h.hex() }))
}

pub(super) fn run_aligned(s: &mut Session, p: &Value) -> Result<Value> {
    let a = point_req("dimaligned", p, "p1")?;
    let b = point_req("dimaligned", p, "p2")?;
    let at = point_req("dimaligned", p, "at")?;
    let k = dim(s, DimKind::Aligned, at, a, b, Vec2::ZERO, str_param(p, "text").unwrap_or(""));
    Ok(json!({ "handle": add_dim(s, k)?.hex() }))
}

pub(super) fn run_ordinate(s: &mut Session, p: &Value) -> Result<Value> {
    let f = point_req("dimordinate", p, "feature")?;
    let l = point_req("dimordinate", p, "leader")?;
    let xtype = p.get("xtype").and_then(Value::as_bool).unwrap_or((l - f).y.abs() > (l - f).x.abs());
    // `feature` and `leader` are world coordinates here, so without an `origin` the values are measured from 0,0.
    let origin = match p.get("origin") {
        None | Some(Value::Null) => Vec2::ZERO,
        Some(v) => crate::cmd::point_value(v).ok_or_else(|| bad("dimordinate", "`origin` must be a point [x, y]"))?,
    };
    let k = dim(s, DimKind::Ordinate { x_type: xtype, rotation: 0.0 }, origin, f, l, Vec2::ZERO, "");
    Ok(json!({ "handle": add_dim(s, k)?.hex() }))
}

/// The last linear/aligned dimension (for CONTINUE/BASELINE).
fn last_linear(s: &Session) -> Option<Dimension> {
    let h = s.last_dim?;
    match &s.doc().ok()?.entity(h)?.kind {
        EntityKind::Dimension(d) if matches!(d.kind, DimKind::Linear { .. } | DimKind::Aligned) => Some(d.clone()),
        _ => None,
    }
}

/// Next dimension in a chain from `prev` to a new second origin.
fn chained(s: &Session, prev: &Dimension, next: Vec2, baseline: bool) -> EntityKind {
    // DIMDLI × the overall scale of the dimension being continued: its overrides (SETVAR DIM*)
    // included, and DIMSCALE 0 falling back to the drawing's DIMSCALE as when it is drawn.
    let spacing = s
        .doc()
        .ok()
        .map(|d| {
            let st = d.dim_style(&prev.style).cloned().unwrap_or_default().with_overrides(&prev.overrides);
            st.baseline_spacing * st.effective_scale(d.header.f64("DIMSCALE", 1.0))
        })
        .filter(|v| v.is_finite())
        .unwrap_or(0.38);
    let dir = match prev.kind {
        DimKind::Linear { rotation } => Vec2::from_angle(rotation),
        _ => (prev.p14.xy() - prev.p13.xy()).normalized(),
    };
    let first = if baseline { prev.p13.xy() } else { prev.p14.xy() };
    let mut defpt = prev.defpt.xy();
    if baseline {
        // Offset the dimension line away from the measured points.
        let n = dir.perp();
        let side = if (defpt - prev.p13.xy()).dot(n) >= 0.0 { 1.0 } else { -1.0 };
        defpt += n * (spacing * side);
    }
    let mut d = Dimension {
        p13: v3(first),
        p14: v3(next),
        defpt: v3(defpt),
        text: String::new(),
        block: None,
        assoc: Vec::new(),
        marks: Default::default(),
        user_text_pos: false,
        ..prev.clone()
    };
    // Drop any temporary DIMTIX override and restore marker from DIMTEDIT Left/Center/Right while
    // keeping a DIMTIX override the source dimension had on its own.
    home_text_inside(&mut d);
    EntityKind::Dimension(d)
}

/// Most dimensions one DIMCONTINUE/DIMBASELINE call adds.
pub(super) const MAX_CHAIN: usize = 100_000;

fn chain_run(s: &mut Session, p: &Value, baseline: bool) -> Result<Value> {
    let id = if baseline { "dimbaseline" } else { "dimcontinue" };
    let pts = p.get("points").and_then(Value::as_array).ok_or_else(|| bad(id, "`points` is required"))?;
    if pts.len() > MAX_CHAIN {
        return Err(bad(id, format!("at most {MAX_CHAIN} `points` per call")));
    }
    let pts = points_param(p, "points").ok_or_else(|| bad(id, "`points` must be a list of points"))?;
    // One snap index for the whole chain: looking up each new point's object by scanning the
    // drawing made long chains quadratic (the added dimensions are no snap targets).
    let snaps = if assoc_enabled(s) { Some(crate::assoc::SnapIndex::new(s.doc()?, &s.space())) } else { None };
    let mut out = Vec::new();
    for q in pts {
        let prev = last_linear(s).ok_or_else(|| bad(id, "no linear dimension to continue"))?;
        let mut k = chained(s, &prev, q, baseline);
        if let (Some(ix), EntityKind::Dimension(dm)) = (&snaps, &mut k) {
            dm.assoc = ix.auto_assoc(&[("p13", dm.p13.xy()), ("p14", dm.p14.xy())]);
        }
        out.push(add_measured(s, k)?.hex());
    }
    Ok(json!({ "handles": out }))
}

pub(super) fn run_continue(s: &mut Session, p: &Value) -> Result<Value> {
    chain_run(s, p, false)
}

pub(super) fn run_baseline(s: &mut Session, p: &Value) -> Result<Value> {
    chain_run(s, p, true)
}

/// The two points a picked object is dimensioned between (DIMLINEAR "select object").
fn object_extent(s: &Session, h: Handle) -> Option<(Vec2, Vec2)> {
    let e = s.doc().ok()?.entity(h)?;
    if let Some((c, r)) = circle_of(s, h).filter(|_| matches!(e.kind, EntityKind::Circle(_))) {
        return Some((c - Vec2::X * r, c + Vec2::X * r));
    }
    e.kind.prims().into_iter().find_map(|pr| match pr {
        Prim::Seg(sg @ (Segment::Line(_) | Segment::Arc { .. })) => Some((sg.start(), sg.end())),
        _ => None,
    })
}

pub(super) struct LinearM {
    aligned: bool,
    pts: Vec<Vec2>,
    rotation: Option<f64>,
    text: DimText,
    selecting: bool,
    /// The selected object: the only one the dimension may be attached to.
    picked: Option<Handle>,
    /// Asking for the dimension line angle (Rotated).
    rotating: bool,
    /// A selected circle (centre, radius): measured across its diameter along the dimension line.
    circle: Option<(Vec2, f64)>,
    /// Keep asking for another pair of origins after a dimension is placed.
    multiple: bool,
}

impl LinearM {
    pub(super) fn new(aligned: bool) -> Self {
        LinearM {
            aligned,
            pts: Vec::new(),
            rotation: None,
            text: DimText::default(),
            selecting: false,
            picked: None,
            rotating: false,
            circle: None,
            multiple: false,
        }
    }

    /// The extension line origins and the kind of the dimension placed at `at`. A selected circle
    /// is measured between the ends of its diameter along the dimension line, whichever way the
    /// line runs (with a turned UCS, Horizontal is not world horizontal).
    fn placed(&self, s: &Session, at: Vec2) -> Option<(Vec2, Vec2, DimKind)> {
        let (&a, &b) = (self.pts.first()?, self.pts.get(1)?);
        let kind = linear_kind(a, b, at, self.rotation, self.aligned, s.input_ucs().rotation());
        if let (Some((c, r)), DimKind::Linear { rotation }) = (self.circle, kind) {
            let d = Vec2::from_angle(rotation) * r;
            return Some((c - d, c + d, kind));
        }
        Some((a, b, kind))
    }
}

impl Interactive for LinearM {
    fn holds_point(&self) -> bool {
        !self.pts.is_empty()
    }
    fn exclusive_undo_batch(&self) -> bool {
        self.multiple
    }

    fn name(&self) -> &'static str {
        if self.aligned { "DIMALIGNED" } else { "DIMLINEAR" }
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if self.rotating {
            return Prompt::new("Specify angle of dimension line", Accept::NUMBER);
        }
        if let Some(p) = self.text.prompt() {
            return p;
        }
        if self.selecting {
            return Prompt::new("Select object to dimension", Accept::POINT);
        }
        match self.pts.len() {
            0 if self.multiple => Prompt::new("Specify first extension line origin", Accept::POINT).default("Finish"),
            0 => Prompt::new("Specify first extension line origin", Accept::POINT).kw(&["Multiple"]).default("select object"),
            1 => Prompt::new("Specify second extension line origin", Accept::POINT).base_opt(self.pts.first().copied()),
            // Once the orientation is forced, only the text options remain.
            _ if self.aligned || self.rotation.is_some() => {
                Prompt::new("Specify dimension line location", Accept::POINT).kw(&["Mtext", "Text", "Angle"])
            }
            _ => Prompt::new("Specify dimension line location", Accept::POINT).kw(&["Mtext", "Text", "Angle", "Horizontal", "Vertical", "Rotated"]),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if self.rotating {
            if let Input::Text(t) = &i {
                let Some(r) = s.angle_settings().direction(t) else {
                    s.echo("Requires a valid angle.");
                    return Ok(Step::Continue);
                };
                self.rotation = Some(r);
            }
            self.rotating = false;
            return Ok(Step::Continue);
        }
        if self.text.answer(s, &i) {
            return Ok(Step::Continue);
        }
        if self.selecting {
            if let Input::Point(p) = i {
                let Some(h) = pick_at(s, p) else {
                    s.echo("*Invalid selection*");
                    return Ok(Step::Continue);
                };
                // The segment nearest the pick, so a polyline is dimensioned along the segment clicked (#3014).
                let seg = s.doc()?.entity(h).and_then(|e| {
                    e.kind
                        .prims()
                        .into_iter()
                        .filter_map(|pr| if let Prim::Seg(sg) = pr { Some(sg) } else { None })
                        .min_by(|x, y| x.closest(p).dist(p).total_cmp(&y.closest(p).dist(p)))
                });
                match seg {
                    Some(sg @ Segment::Line(_)) | Some(sg @ Segment::Arc { .. }) => {
                        self.pts = vec![sg.start(), sg.end()];
                        self.picked = Some(h);
                        self.selecting = false;
                    }
                    None => {
                        if let Some((c, r)) = circle_of(s, h) {
                            // Across the diameter along the UCS X axis, until the dimension line
                            // says which way to measure.
                            let x = Vec2::from_angle(s.input_ucs().rotation());
                            self.pts = vec![c - x * r, c + x * r];
                            self.circle = Some((c, r));
                            self.picked = Some(h);
                            self.selecting = false;
                        } else {
                            s.echo("Object cannot be dimensioned this way.");
                        }
                    }
                }
            }
            return Ok(Step::Continue);
        }
        match (self.pts.len(), i) {
            (0, Input::Keyword(k)) if k == "Multiple" => {
                self.multiple = true;
                Ok(Step::Continue)
            }
            (0, Input::Enter) if self.multiple => Ok(Step::Done),
            (0, Input::Enter) => {
                self.selecting = true;
                Ok(Step::Continue)
            }
            (n, Input::Point(p)) if n < 2 => {
                self.pts.push(p);
                Ok(Step::Continue)
            }
            (_, Input::Point(at)) => {
                let Some((a, b, kind)) = self.placed(s, at) else { return Ok(Step::Continue) };
                let k = self.text.apply(dim(s, kind, at, a, b, Vec2::ZERO, ""));
                match self.picked {
                    Some(o) => add_dim_on(s, k, o)?,
                    None => add_dim(s, k)?,
                };
                if let Some(EntityKind::Dimension(d)) = s.last_dim.and_then(|h| s.doc().ok()?.entity(h).map(|e| e.kind.clone())) {
                    // Measured in the space it was drawn in: a negative DIMLFAC applies in paper space.
                    let g = cadcraft_render::dimension_in_space(s.doc()?, &d, s.space().is_paper());
                    s.echo(format!("Dimension text = {}", g.value));
                }
                if self.multiple {
                    self.pts.clear();
                    self.circle = None;
                    self.picked = None;
                    self.rotation = None;
                    self.text = DimText::default();
                    Ok(Step::Continue)
                } else {
                    Ok(Step::Done)
                }
            }
            (_, Input::Keyword(k)) => {
                match k.as_str() {
                    "Horizontal" => self.rotation = Some(s.input_ucs().rotation()),
                    "Vertical" => self.rotation = Some(s.input_ucs().rotation() + std::f64::consts::FRAC_PI_2),
                    "Rotated" => self.rotating = true,
                    other => {
                        self.text.keyword(other);
                    }
                }
                Ok(Step::Continue)
            }
            (_, Input::Enter) => Ok(Step::Cancel),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        match self.pts.as_slice() {
            [a] => vec![crate::cmd::helpers::line(*a, c)],
            [_, _] => self.placed(s, c).map(|(a, b, kind)| self.text.apply(dim(s, kind, c, a, b, Vec2::ZERO, ""))).into_iter().collect(),
            _ => Vec::new(),
        }
    }
}

/// What DIMORDINATE is asking for besides a feature: the datum point, or a dimension to take it from.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum OrdinateAsk {
    #[default]
    Feature,
    Origin,
    Select,
}

#[derive(Default)]
pub(super) struct OrdinateM {
    ask: OrdinateAsk,
    feature: Option<Vec2>,
    /// Xdatum / Ydatum: the forced ordinate type (`true` = X datum).
    xtype: Option<bool>,
    /// The ordinate type of the dimension before: the next ones keep it, so they all run the same
    /// way as the dimension that marks the zero, however the leader is pointed.
    axis: Option<bool>,
    text: DimText,
    /// The point the values are measured from once Origin or Select has set one, kept for every
    /// dimension of this command. Without one, the origin of the UCS (or, after Zero, the feature of
    /// the first dimension).
    origin: Option<Vec2>,
    /// Zero: the feature of the first dimension is the origin, so that dimension reads 0 and the
    /// next ones measure from it.
    zero: bool,
}

impl OrdinateM {
    /// Whether the dimension measures X: as asked with Xdatum or Ydatum, else as the one before,
    /// else from the way the leader points.
    fn is_x(&self, f: Vec2, l: Vec2, rotation: f64) -> bool {
        let (leader, x_axis) = (l - f, Vec2::from_angle(rotation));
        self.xtype.or(self.axis).unwrap_or(leader.dot(x_axis.perp()).abs() > leader.dot(x_axis).abs())
    }

    fn kind(&self, s: &Session, f: Vec2, l: Vec2) -> EntityKind {
        // The datum and the axes are those of the current UCS, as the typed points are in it.
        let (ucs_origin, rotation) = s.ordinate_frame();
        let x = self.is_x(f, l, rotation);
        let origin = self.origin.unwrap_or(if self.zero { f } else { ucs_origin });
        self.text.apply(dim(s, DimKind::Ordinate { x_type: x, rotation }, origin, f, l, Vec2::ZERO, ""))
    }

    /// The origin an existing ordinate dimension measures from, and whether it measures X.
    fn origin_of(s: &Session, h: Handle) -> Option<(Vec2, bool)> {
        match &s.doc().ok()?.entity(h)?.kind {
            EntityKind::Dimension(d) => match d.kind {
                DimKind::Ordinate { x_type, .. } => Some((d.defpt.xy(), x_type)),
                _ => None,
            },
            _ => None,
        }
    }
}

impl Interactive for OrdinateM {
    fn name(&self) -> &'static str {
        "DIMORDINATE"
    }
    /// Once an origin is chosen the command stays for a row of dimensions, which end as one undo
    /// step: an edit made from outside meanwhile would land inside it, so it waits for Enter.
    fn exclusive_undo_batch(&self) -> bool {
        self.origin.is_some() || self.zero
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.ask {
            OrdinateAsk::Origin => return Prompt::new("Specify the origin the values are measured from", Accept::POINT),
            OrdinateAsk::Select => return Prompt::new("Select an ordinate dimension to measure from its origin", Accept::SELECT),
            OrdinateAsk::Feature => {}
        }
        if let Some(p) = self.text.prompt() {
            return p;
        }
        match (self.feature, self.xtype) {
            (None, _) => Prompt::new("Specify feature location", Accept::POINT).kw(&["Origin", "Select", "Zero"]),
            (Some(f), None) => Prompt::new("Specify leader endpoint", Accept::POINT).kw(&["Xdatum", "Ydatum", "Mtext", "Text", "Angle"]).base(f),
            (Some(f), Some(_)) => Prompt::new("Specify leader endpoint", Accept::POINT).kw(&["Mtext", "Text", "Angle"]).base(f),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (self.ask, i) {
            (OrdinateAsk::Origin, Input::Point(p)) => {
                self.origin = Some(p);
                self.ask = OrdinateAsk::Feature;
                Ok(Step::Continue)
            }
            (OrdinateAsk::Select, Input::Pick(hs)) => {
                match hs.first().and_then(|h| Self::origin_of(s, *h)) {
                    Some((o, x)) => {
                        self.origin = Some(o);
                        self.axis = Some(x);
                        // A window corner a missed click left (the pick may have come by a word such as
                        // Last, which does not use it) is dropped, so a later Select starts afresh.
                        s.pending_window = None;
                        self.ask = OrdinateAsk::Feature;
                    }
                    None => s.echo("That is not an ordinate dimension."),
                }
                Ok(Step::Continue)
            }
            // Enter with nothing chosen goes back to the feature prompt, the origin unchanged. A
            // selection corner a click on empty space left is dropped, so the next Select starts afresh.
            (OrdinateAsk::Origin | OrdinateAsk::Select, Input::Enter) => {
                s.pending_window = None;
                self.ask = OrdinateAsk::Feature;
                Ok(Step::Continue)
            }
            (OrdinateAsk::Origin | OrdinateAsk::Select, _) => Ok(Step::Continue),
            (OrdinateAsk::Feature, i) => self.input_feature(s, i),
        }
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        if self.ask != OrdinateAsk::Feature {
            return Vec::new();
        }
        self.feature.map(|f| vec![self.kind(s, f, c)]).unwrap_or_default()
    }
}

impl OrdinateM {
    fn input_feature(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if self.text.answer(s, &i) {
            return Ok(Step::Continue);
        }
        match (self.feature, i) {
            (None, Input::Keyword(k)) => {
                match k.as_str() {
                    "Origin" => self.ask = OrdinateAsk::Origin,
                    // Zero replaces an origin set before: the next feature becomes the origin. The type
                    // carried from a dimension picked with Select or placed before goes with it, so the
                    // leader of that first dimension decides the type.
                    "Zero" => {
                        self.zero = true;
                        self.origin = None;
                        self.axis = None;
                    }
                    "Select" => self.ask = OrdinateAsk::Select,
                    _ => {}
                }
                Ok(Step::Continue)
            }
            (None, Input::Point(p)) => {
                self.feature = Some(p);
                Ok(Step::Continue)
            }
            (Some(_), Input::Keyword(k)) => {
                match k.as_str() {
                    "Xdatum" => self.xtype = Some(true),
                    "Ydatum" => self.xtype = Some(false),
                    other => {
                        self.text.keyword(other);
                    }
                }
                Ok(Step::Continue)
            }
            (Some(f), Input::Point(l)) => {
                if self.zero {
                    self.origin.get_or_insert(f);
                }
                let axis = self.is_x(f, l, s.ordinate_frame().1);
                add_dim(s, self.kind(s, f, l))?;
                // A plain call makes one dimension and ends, so a script or routine written for one dimension per call
                // goes on with the next command. With an origin chosen (Origin, Select or Zero) the command stays for a row of
                // dimensions from it.
                if self.origin.is_none() {
                    return Ok(Step::Done);
                }
                // Ready for the next feature: the text options are asked again, the origin and the
                // ordinate type stay, and Enter at the feature prompt ends the command.
                *self = OrdinateM { origin: self.origin, axis: Some(axis), ..OrdinateM::default() };
                Ok(Step::Continue)
            }
            (None, Input::Enter) => Ok(Step::Done),
            (Some(_), Input::Enter) => Ok(Step::Cancel),
            _ => Ok(Step::Continue),
        }
    }
}

pub(super) struct ChainM {
    baseline: bool,
    created: Vec<Handle>,
}

impl ChainM {
    pub(super) fn new(_s: &Session, baseline: bool) -> Self {
        ChainM { baseline, created: Vec::new() }
    }
}

impl Interactive for ChainM {
    fn name(&self) -> &'static str {
        if self.baseline { "DIMBASELINE" } else { "DIMCONTINUE" }
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        if last_linear(s).is_none() {
            s.echo("No linear dimension to continue. Create one with DIMLINEAR first.");
            return Ok(Step::Done);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        Prompt::new("Specify a second extension line origin", Accept::POINT)
            .kw(&["Select", "Undo"])
            .default("Select")
            .base_opt(last_linear(s).map(|d| if self.baseline { d.p13.xy() } else { d.p14.xy() }))
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Point(p) => {
                let prev = last_linear(s).ok_or_else(|| EngineError::Other("no linear dimension".into()))?;
                let k = chained(s, &prev, p, self.baseline);
                self.created.push(add_dim(s, k)?);
                Ok(Step::Continue)
            }
            Input::Keyword(k) if k == "Undo" => {
                if let Some(h) = self.created.pop() {
                    s.doc_mut()?.remove_entity(h);
                    s.last_dim = self.created.last().copied();
                }
                Ok(Step::Continue)
            }
            Input::Enter => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        last_linear(s).map(|d| vec![chained(s, &d, c, self.baseline)]).unwrap_or_default()
    }
}
