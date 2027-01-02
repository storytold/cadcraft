//! What the Properties palette shows for a selection: groups of rows, each with the
//! `properties.set` key that changes it, the value the objects share (or *VARIES*), how the
//! value reads in the drawing's units, and whether it can be edited. `properties.describe`
//! returns the same description, so the palette, Quick Properties and agents read one list.
//!
//! Text, MText, Dimension, Leader, images and layout viewports have their own groups; other objects have the
//! General group only (the palette draws their rows itself). Dimension rows are the dimension style variables,
//! valued as the dimension draws them (its style with its overrides); setting one stores a
//! per-dimension override, as AutoCAD's Properties palette does (DIMOVERRIDE).

use std::collections::HashSet;

use cadcraft_doc::{
    ArcText, ArcTextAlign, Attrib, DimKind, DimStyle, Dimension, Drawing, Entity, EntityKind, HAlign, Handle, Image, Leader, Lineweight, MText, Text,
    Transparency, VAlign, Viewport,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::units;

/// What a row shows when the described objects don't share a value.
pub const VARIES: &str = "*VARIES*";

/// MTEXT line pitch per unit of text height at line spacing factor 1 (the layout's 5/3 in
/// `cadcraft_fonts`): Line space distance = factor × text height × `LINE_PITCH`.
pub const LINE_PITCH: f64 = 5.0 / 3.0;

/// Above this many dimensions, their measurement and text position aren't worked out (each
/// needs the dimension's geometry); the rows show *VARIES*.
const GEOMETRY_CAP: usize = 256;

/// The Properties of a selection.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Description {
    /// The object types selected and how many of each, in the order first selected.
    pub types: Vec<TypeCount>,
    /// The type the description is limited to; `None`: every selected object.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<&'static str>,
    /// How many objects the rows describe.
    pub count: usize,
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TypeCount {
    #[serde(rename = "type")]
    pub name: &'static str,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Group {
    pub name: &'static str,
    pub rows: Vec<Row>,
}

/// One property of the described objects.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The `properties.set` key that changes it.
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// The value every described object has; `null` when they differ.
    pub value: Value,
    pub varies: bool,
    /// The value as shown: lengths in the drawing's units (LUNITS/LUPREC), angles in its angle
    /// units (AUNITS/AUPREC), choices by their label; *VARIES* when the objects differ.
    pub display: String,
    pub editable: bool,
    /// Why the row can't be edited, or what decides its value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Dimension rows: a described dimension overrides its style here.
    #[serde(skip_serializing_if = "is_false")]
    pub overridden: bool,
    /// The values a choice or style row can take.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Choice>,
    /// One of the rows Quick Properties shows.
    #[serde(skip_serializing_if = "is_false")]
    pub quick: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Row {
    fn quick(mut self) -> Self {
        self.quick = true;
        self
    }
    fn read_only(mut self) -> Self {
        self.editable = false;
        self
    }
    fn overridden_if(mut self, overridden: bool) -> Self {
        self.overridden = overridden;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Choice {
    pub value: Value,
    pub label: String,
}

impl Choice {
    fn new(value: Value, label: impl Into<String>) -> Self {
        Choice { value, label: label.into() }
    }
}

/// How a row's value is entered and shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// One line of text.
    Text,
    /// MTEXT contents, inline formatting codes included.
    Contents,
    /// A plain number (factors, scales).
    Number,
    /// A whole number from 0 to 100.
    Percent,
    /// A length in drawing units.
    Distance,
    /// A layout viewport's scale: `value` is paper units per model unit, `display` a ratio such
    /// as `1:50`; `properties.set` takes either.
    Scale,
    /// An angle in degrees.
    Angle,
    /// A direction (a text's rotation): `value` is in degrees counterclockwise from +X, as
    /// `properties.set` takes it; `display` shows it as the drawing measures directions, from
    /// ANGBASE in the ANGDIR sense (#1275).
    Direction,
    Bool,
    /// One of `options`.
    Choice,
    Color,
    Layer,
    Linetype,
    Lineweight,
    Transparency,
    TextStyle,
    DimStyle,
}

/// A transparency as `properties.set` takes it: "ByLayer", "ByBlock" or a percentage.
pub fn transparency_value(t: Transparency) -> Value {
    match t {
        Transparency::Percent(p) => json!(p),
        other => json!(other.name()),
    }
}

/// The Properties of the objects `handles` (model space and layouts), limited to the objects
/// of type `filter` (a name from [`Description::types`]) when it names one. Handles that don't
/// name an object are left out.
pub fn describe(d: &Drawing, handles: &[Handle], filter: Option<&str>) -> Description {
    let mut seen = HashSet::new();
    let all: Vec<&Entity> = handles.iter().filter(|h| seen.insert(**h)).filter_map(|h| d.entity(*h).map(|e| &**e)).collect();
    let mut types: Vec<TypeCount> = Vec::new();
    for e in &all {
        let name = e.kind.type_name();
        match types.iter_mut().find(|t| t.name == name) {
            Some(t) => t.count += 1,
            None => types.push(TypeCount { name, count: 1 }),
        }
    }
    let filter = filter.and_then(|f| types.iter().find(|t| t.name.eq_ignore_ascii_case(f.trim())).map(|t| t.name));
    let ents: Vec<&Entity> = all.into_iter().filter(|e| filter.is_none_or(|f| e.kind.type_name() == f)).collect();
    let c = Ctx::new(d);
    let mut groups = Vec::new();
    if !ents.is_empty() {
        groups.push(general(&c, &ents));
        let texts: Vec<&Text> = ents.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t) } else { None }).collect();
        let mtexts: Vec<&MText> = ents.iter().filter_map(|e| if let EntityKind::MText(t) = &e.kind { Some(t) } else { None }).collect();
        let arc_texts: Vec<&ArcText> = ents.iter().filter_map(|e| if let EntityKind::ArcText(t) = &e.kind { Some(t) } else { None }).collect();
        let dims: Vec<&Dimension> = ents.iter().filter_map(|e| if let EntityKind::Dimension(t) = &e.kind { Some(t) } else { None }).collect();
        // The sheet's own viewport has no scale or lock: beside other viewports (everything on a
        // layout selected) the rows are theirs.
        let only_viewports = ents.iter().all(|e| matches!(e.kind, EntityKind::Viewport(_)));
        let viewports: Vec<&Viewport> =
            ents.iter().filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some(v) } else { None }).filter(|v| !v.is_sheet()).collect();
        let leaders: Vec<&Leader> = ents.iter().filter_map(|e| if let EntityKind::Leader(l) = &e.kind { Some(l) } else { None }).collect();
        let attdefs: Vec<&Attrib> = ents.iter().filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a) } else { None }).collect();
        let images: Vec<&Image> = ents.iter().filter_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i) } else { None }).collect();
        // Type groups only when every described object is of that type (AutoCAD shows the
        // common properties of a mixed selection).
        if texts.len() == ents.len() {
            groups.extend(text_groups(&c, &ents, &texts));
        } else if mtexts.len() == ents.len() {
            groups.extend(mtext_groups(&c, &ents, &mtexts));
        } else if arc_texts.len() == ents.len() {
            groups.extend(arc_text_groups(&c, &arc_texts));
        } else if dims.len() == ents.len() {
            groups.extend(dimension_groups(&c, &ents, &dims));
        } else if leaders.len() == ents.len() {
            groups.push(leader_group(&c, &leaders));
        } else if only_viewports && !viewports.is_empty() {
            groups.push(viewport_group(&c, &viewports));
        } else if images.len() == ents.len() {
            groups.push(image_group(&c, &images));
        } else if attdefs.len() == ents.len() {
            groups.extend(attdef_groups(&c, &ents, &attdefs));
        }
    }
    Description { types, filter, count: ents.len(), groups }
}

/// Unit settings and the drawing, for formatting rows.
struct Ctx<'a> {
    d: &'a Drawing,
    lunits: i64,
    luprec: i64,
    aunits: i64,
    auprec: i64,
    angles: units::AngleSettings,
}

impl<'a> Ctx<'a> {
    fn new(d: &'a Drawing) -> Self {
        let h = &d.header;
        Ctx {
            d,
            lunits: h.i64("LUNITS", 2),
            luprec: h.i64("LUPREC", 4),
            aunits: h.i64("AUNITS", 0),
            auprec: h.i64("AUPREC", 0),
            angles: units::AngleSettings::from_header(h),
        }
    }

    fn distance(&self, v: f64) -> String {
        units::format_distance(v, self.lunits, self.luprec)
    }

    /// `deg` in the drawing's angle units.
    fn angle(&self, deg: f64) -> String {
        units::format_angle(deg.to_radians(), self.aunits, self.auprec)
    }

    fn show(&self, kind: Kind, v: &Value, options: &[Choice]) -> String {
        match kind {
            Kind::Distance => v.as_f64().map(|x| self.distance(x)).unwrap_or_default(),
            Kind::Number => v.as_f64().map(|x| format!("{x:.4}")).unwrap_or_default(),
            Kind::Scale => v.as_f64().map(scale_text).unwrap_or_default(),
            Kind::Angle => v.as_f64().map(|x| self.angle(x)).unwrap_or_default(),
            Kind::Direction => v.as_f64().map(|x| self.angle(self.angles.shown(x.to_radians()).to_degrees())).unwrap_or_default(),
            Kind::Bool => (if v.as_bool() == Some(true) { "Yes" } else { "No" }).to_string(),
            Kind::Choice => options.iter().find(|o| o.value == *v).map(|o| o.label.clone()).unwrap_or_else(|| plain(v)),
            _ => plain(v),
        }
    }

    /// A row valued by `values` (one per described object).
    fn row(&self, key: &'static str, label: &'static str, kind: Kind, values: impl IntoIterator<Item = Value>) -> Row {
        self.choice(key, label, kind, Vec::new(), values)
    }

    /// A row with options (a choice, or a style picked from the drawing's styles).
    fn choice(&self, key: &'static str, label: &'static str, kind: Kind, options: Vec<Choice>, values: impl IntoIterator<Item = Value>) -> Row {
        let mut it = values.into_iter();
        let first = it.next().unwrap_or(Value::Null);
        let varies = it.any(|v| !same(&v, &first));
        let (value, display) = if varies { (Value::Null, VARIES.to_string()) } else { (first.clone(), self.show(kind, &first, &options)) };
        Row { key, label, kind, value, varies, display, editable: true, note: None, overridden: false, options, quick: false }
    }

    fn text_styles(&self) -> Vec<Choice> {
        self.d.text_styles.iter().map(|t| Choice::new(json!(t.name), t.name.clone())).collect()
    }

    fn dim_styles(&self) -> Vec<Choice> {
        self.d.dim_styles.iter().map(|t| Choice::new(json!(t.name), t.name.clone())).collect()
    }
}

/// A value as plain text: strings as they are, numbers and booleans as JSON writes them.
fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn general(c: &Ctx, ents: &[&Entity]) -> Group {
    let rows = vec![
        c.row("color", "Color", Kind::Color, ents.iter().map(|e| json!(e.common.color.name()))),
        c.row("layer", "Layer", Kind::Layer, ents.iter().map(|e| json!(e.common.layer))).quick(),
        c.row("linetype", "Linetype", Kind::Linetype, ents.iter().map(|e| json!(e.common.linetype))),
        c.row("ltscale", "Linetype scale", Kind::Number, ents.iter().map(|e| json!(e.common.ltscale))),
        c.row("lineweight", "Lineweight", Kind::Lineweight, ents.iter().map(|e| json!(e.common.lineweight.name()))),
        c.row("transparency", "Transparency", Kind::Transparency, ents.iter().map(|e| transparency_value(e.common.transparency))),
        c.row("hyperlink", "Hyperlink", Kind::Text, ents.iter().map(|e| json!(e.common.hyperlink().map(|l| l.address()).unwrap_or_default()))),
    ];
    Group { name: "General", rows }
}

fn annotative(c: &Ctx, ents: &[&Entity]) -> Row {
    c.row("annotative", "Annotative", Kind::Bool, ents.iter().map(|e| json!(cadcraft_doc::is_annotative(e)))).quick()
}

/// TEXT justifications as `properties.set` takes them, with their labels.
pub const TEXT_JUSTIFY: &[(&str, &str)] = &[
    ("Left", "Left"),
    ("Center", "Center"),
    ("Right", "Right"),
    ("Align", "Align"),
    ("Middle", "Middle"),
    ("Fit", "Fit"),
    ("TL", "Top left"),
    ("TC", "Top center"),
    ("TR", "Top right"),
    ("ML", "Middle left"),
    ("MC", "Middle center"),
    ("MR", "Middle right"),
    ("BL", "Bottom left"),
    ("BC", "Bottom center"),
    ("BR", "Bottom right"),
];

/// MTEXT attachments 1–9 as `properties.set` takes them, with their labels.
pub const MTEXT_JUSTIFY: &[(&str, &str)] = &[
    ("TL", "Top left"),
    ("TC", "Top center"),
    ("TR", "Top right"),
    ("ML", "Middle left"),
    ("MC", "Middle center"),
    ("MR", "Middle right"),
    ("BL", "Bottom left"),
    ("BC", "Bottom center"),
    ("BR", "Bottom right"),
];

fn options(list: &[(&str, &str)]) -> Vec<Choice> {
    list.iter().map(|(v, l)| Choice::new(json!(v), *l)).collect()
}

/// The justification code of a TEXT (one of [`TEXT_JUSTIFY`]).
pub fn text_justify(t: &Text) -> &'static str {
    justify_code(t.halign, t.valign)
}

/// The justification code of a horizontal and vertical alignment (one of [`TEXT_JUSTIFY`]).
pub(crate) fn justify_code(halign: HAlign, valign: VAlign) -> &'static str {
    match (halign, valign) {
        (HAlign::Aligned, _) => "Align",
        (HAlign::Fit, _) => "Fit",
        (HAlign::Middle, _) => "Middle",
        (HAlign::Left, VAlign::Baseline) => "Left",
        (HAlign::Center, VAlign::Baseline) => "Center",
        (HAlign::Right, VAlign::Baseline) => "Right",
        (HAlign::Left, VAlign::Top) => "TL",
        (HAlign::Center, VAlign::Top) => "TC",
        (HAlign::Right, VAlign::Top) => "TR",
        (HAlign::Left, VAlign::Middle) => "ML",
        (HAlign::Center, VAlign::Middle) => "MC",
        (HAlign::Right, VAlign::Middle) => "MR",
        (HAlign::Left, VAlign::Bottom) => "BL",
        (HAlign::Center, VAlign::Bottom) => "BC",
        (HAlign::Right, VAlign::Bottom) => "BR",
    }
}

/// The justification code of an MTEXT attachment (1–9; anything else reads as top left).
pub fn mtext_justify(attach: u8) -> &'static str {
    MTEXT_JUSTIFY.get(usize::from(attach.max(1)) - 1).map_or("TL", |(code, _)| *code)
}

fn text_groups(c: &Ctx, ents: &[&Entity], texts: &[&Text]) -> Vec<Group> {
    let mut text = vec![
        c.row("text", "Contents", Kind::Text, texts.iter().map(|t| json!(t.value))).quick(),
        c.choice("style", "Style", Kind::TextStyle, c.text_styles(), texts.iter().map(|t| json!(t.style))).quick(),
        annotative(c, ents),
        c.choice("justify", "Justification", Kind::Choice, options(TEXT_JUSTIFY), texts.iter().map(|t| json!(text_justify(t)))).quick(),
        c.row("height", "Height", Kind::Distance, texts.iter().map(|t| json!(t.height))).quick(),
        c.row("rotation", "Rotation", Kind::Direction, texts.iter().map(|t| json!(t.rotation.to_degrees()))).quick(),
        c.row("widthFactor", "Width factor", Kind::Number, texts.iter().map(|t| json!(t.width_factor))),
        c.row("oblique", "Obliquing", Kind::Angle, texts.iter().map(|t| json!(t.oblique.to_degrees()))),
    ];
    // Aligned and fit text sit between two points: the second is the text alignment point.
    let second: Option<Vec<cadcraft_geom::Vec3>> =
        texts.iter().map(|t| if matches!(t.halign, HAlign::Aligned | HAlign::Fit) { t.align_pt } else { None }).collect();
    if let Some(pts) = second {
        text.push(c.row("alignmentX", "Text alignment X", Kind::Distance, pts.iter().map(|p| json!(p.x))));
        text.push(c.row("alignmentY", "Text alignment Y", Kind::Distance, pts.iter().map(|p| json!(p.y))));
    }
    // The position is the point the text is placed by (see `Text::justify_point`).
    let geometry = vec![
        c.row("positionX", "Position X", Kind::Distance, texts.iter().map(|t| json!(t.justify_point().x))),
        c.row("positionY", "Position Y", Kind::Distance, texts.iter().map(|t| json!(t.justify_point().y))),
        c.row("positionZ", "Position Z", Kind::Distance, texts.iter().map(|t| json!(t.insert.z))),
    ];
    // The text's own effects (new text takes them from its style).
    let misc = vec![
        c.row("upsideDown", "Upside down", Kind::Bool, texts.iter().map(|t| json!(t.upside_down))),
        c.row("backwards", "Backwards", Kind::Bool, texts.iter().map(|t| json!(t.backwards))),
    ];
    vec![Group { name: "Text", rows: text }, Group { name: "Geometry", rows: geometry }, Group { name: "Misc", rows: misc }]
}

/// Where a text along an arc runs, as `properties.set` takes it, with the labels.
const ARC_TEXT_JUSTIFY: &[(&str, &str)] = &[("fit", "Fit"), ("left", "Left"), ("right", "Right"), ("center", "Center")];
const ARC_TEXT_SIDES: &[(&str, &str)] = &[("convex", "Outside"), ("concave", "Inside")];
const ARC_TEXT_DIRECTIONS: &[(&str, &str)] = &[("outward", "Outward"), ("inward", "Inward")];

fn arc_text_groups(c: &Ctx, texts: &[&ArcText]) -> Vec<Group> {
    fn of<'a>(texts: &'a [&ArcText], f: impl Fn(&ArcText) -> Value + 'a) -> impl Iterator<Item = Value> + 'a {
        texts.iter().map(move |t| f(t))
    }
    let choice = |key, label, list, on: fn(&ArcText) -> Value| c.choice(key, label, Kind::Choice, options(list), of(texts, on));
    let flag = |key, label, on: fn(&ArcText) -> bool| c.row(key, label, Kind::Bool, of(texts, move |t| json!(on(t))));
    let distance = |key, label, v: fn(&ArcText) -> f64| c.row(key, label, Kind::Distance, of(texts, move |t| json!(v(t))));
    let shut = |row: Row, why: &str| Row { note: Some(why.to_string()), ..row.read_only() };
    let mut spacing = distance("letterSpacing", "Letter spacing", |t| t.spacing);
    if texts.iter().any(|t| t.align == ArcTextAlign::Fit) {
        spacing = shut(spacing, "Fit sets the spacing from the length of the arc");
    }
    // Offsets that place nothing as the text runs now.
    let mut left = distance("leftOffset", "Left offset", |t| t.left_offset);
    if texts.iter().any(|t| !t.align.uses_left_offset()) {
        left = shut(left, "Only Fit and Left use the left offset");
    }
    let mut right = distance("rightOffset", "Right offset", |t| t.right_offset);
    if texts.iter().any(|t| !t.align.uses_right_offset()) {
        right = shut(right, "Only Fit and Right use the right offset");
    }
    let mut big_font = c.row("bigFont", "Big font", Kind::Text, of(texts, |t| json!(t.big_font)));
    if texts.iter().any(|t| t.font.trim().is_empty()) {
        big_font = shut(big_font, "The style's big font is used until the text has a font of its own");
    }
    let text = vec![
        c.row("text", "Contents", Kind::Text, of(texts, |t| json!(t.value))).quick(),
        c.choice("style", "Style", Kind::TextStyle, c.text_styles(), of(texts, |t| json!(t.style))).quick(),
        c.row("font", "Font", Kind::Text, of(texts, |t| json!(t.font))),
        big_font,
        choice("justify", "Justification", ARC_TEXT_JUSTIFY, |t| json!(t.align)).quick(),
        distance("height", "Height", |t| t.height).quick(),
        c.row("widthFactor", "Width factor", Kind::Number, of(texts, |t| json!(t.width_factor))),
        spacing,
        flag("bold", "Bold", |t| t.bold),
        flag("italic", "Italic", |t| t.italic),
        flag("underline", "Underline", |t| t.underline),
        choice("side", "Side of the arc", ARC_TEXT_SIDES, |t| json!(if t.concave { "concave" } else { "convex" })),
        choice("direction", "Letter tops", ARC_TEXT_DIRECTIONS, |t| json!(if t.inward { "inward" } else { "outward" })),
        flag("reversed", "Reversed order", |t| t.reversed),
        distance("arcOffset", "Offset from arc", |t| t.offset),
        left,
        right,
    ];
    let geometry = vec![
        distance("centerX", "Center X", |t| t.center.x),
        distance("centerY", "Center Y", |t| t.center.y),
        distance("centerZ", "Center Z", |t| t.center.z),
        distance("radius", "Radius", |t| t.radius),
        c.row("startAngle", "Start angle", Kind::Angle, of(texts, |t| json!(t.start.to_degrees()))),
        c.row("endAngle", "End angle", Kind::Angle, of(texts, |t| json!(t.end.to_degrees()))),
    ];
    vec![Group { name: "Text", rows: text }, Group { name: "Geometry", rows: geometry }]
}

/// An attribute definition's rows: its tag, prompt and default value in place of a text's
/// contents, the text rows TEXT has, and its modes.
fn attdef_groups(c: &Ctx, ents: &[&Entity], defs: &[&Attrib]) -> Vec<Group> {
    let texts: Vec<&Text> = defs.iter().map(|a| &a.text).collect();
    let mut groups = text_groups(c, ents, &texts);
    if let Some(text) = groups.iter_mut().find(|g| g.name == "Text") {
        text.rows.retain(|r| r.key != "text");
        text.rows.splice(
            0..0,
            [
                c.row("tag", "Tag", Kind::Text, defs.iter().map(|a| json!(a.tag))).quick(),
                c.row("prompt", "Prompt", Kind::Text, defs.iter().map(|a| json!(a.prompt))).quick(),
                c.row("text", "Default", Kind::Text, defs.iter().map(|a| json!(a.text.value))).quick(),
            ],
        );
    }
    if let Some(misc) = groups.iter_mut().find(|g| g.name == "Misc") {
        misc.rows.splice(
            0..0,
            [
                c.row("invisible", "Invisible", Kind::Bool, defs.iter().map(|a| json!(a.invisible))),
                c.row("constant", "Constant", Kind::Bool, defs.iter().map(|a| json!(a.constant))),
                c.row("verify", "Verify", Kind::Bool, defs.iter().map(|a| json!(a.modes.verify))),
                c.row("preset", "Preset", Kind::Bool, defs.iter().map(|a| json!(a.modes.preset))),
                c.row("lockPosition", "Lock position", Kind::Bool, defs.iter().map(|a| json!(a.modes.lock_position))),
            ],
        );
    }
    groups
}

fn mtext_groups(c: &Ctx, ents: &[&Entity], mts: &[&MText]) -> Vec<Group> {
    let spacing = vec![Choice::new(json!("atLeast"), "At least"), Choice::new(json!("exactly"), "Exactly")];
    let columns = |t: &MText| match &t.columns {
        None => "None".to_string(),
        Some(col) => match col.kind {
            cadcraft_doc::MTextColumnType::Static => format!("Static ({})", col.count.max(1)),
            cadcraft_doc::MTextColumnType::Dynamic => "Dynamic".to_string(),
        },
    };
    let text = vec![
        c.row("text", "Contents", Kind::Contents, mts.iter().map(|t| json!(t.contents))).quick(),
        c.choice("style", "Style", Kind::TextStyle, c.text_styles(), mts.iter().map(|t| json!(t.style))).quick(),
        annotative(c, ents),
        c.choice("justify", "Justification", Kind::Choice, options(MTEXT_JUSTIFY), mts.iter().map(|t| json!(mtext_justify(t.attach)))).quick(),
        c.row("height", "Text height", Kind::Distance, mts.iter().map(|t| json!(t.height))).quick(),
        c.row("rotation", "Rotation", Kind::Direction, mts.iter().map(|t| json!(t.rotation.to_degrees()))).quick(),
        c.row("lineSpacing", "Line space factor", Kind::Number, mts.iter().map(|t| json!(t.line_spacing))),
        c.row("lineSpacingDistance", "Line space distance", Kind::Distance, mts.iter().map(|t| json!(t.line_spacing * t.height * LINE_PITCH))),
        c.choice(
            "lineSpacingStyle",
            "Line space style",
            Kind::Choice,
            spacing,
            mts.iter().map(|t| json!(if t.line_spacing_exact { "exactly" } else { "atLeast" })),
        ),
        c.row("width", "Defined width", Kind::Distance, mts.iter().map(|t| json!(t.width))),
        c.row("columns", "Columns", Kind::Text, mts.iter().map(|t| json!(columns(t)))).read_only(),
    ];
    let geometry = vec![
        c.row("positionX", "Position X", Kind::Distance, mts.iter().map(|t| json!(t.insert.x))),
        c.row("positionY", "Position Y", Kind::Distance, mts.iter().map(|t| json!(t.insert.y))),
        c.row("positionZ", "Position Z", Kind::Distance, mts.iter().map(|t| json!(t.insert.z))),
    ];
    vec![Group { name: "Text", rows: text }, Group { name: "Geometry", rows: geometry }]
}

/// A viewport scale (paper units per model unit) as a ratio: `1:50`, `2:1`, `1:37.5`.
fn scale_text(scale: f64) -> String {
    let n = |x: f64| {
        // To 15 significant digits first: one ratio set on viewports of different heights
        // divides back to numbers a rounding apart, which then seldom read as two ratios.
        let x = format!("{x:.14e}").parse().ok().filter(|r: &f64| r.is_finite()).unwrap_or(x);
        let t = format!("{x:.6}");
        t.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    if scale >= 1.0 { format!("{}:1", n(scale)) } else { format!("1:{}", n(1.0 / scale)) }
}

/// A viewport scale as typed, in paper units per model unit: a ratio (`1:50`, `1/50`) or a number.
/// `None` when the text is no scale.
pub fn parse_scale(text: &str) -> Option<f64> {
    crate::cmd::parse_scale(&json!(text))
}

/// Images: how they are shown.
fn image_group(c: &Ctx, images: &[&Image]) -> Group {
    let row = |key, label, value: fn(&Image) -> u8| c.row(key, label, Kind::Percent, images.iter().map(|i| json!(value(i))));
    Group {
        name: "Image",
        rows: vec![row("brightness", "Brightness", |i| i.brightness), row("contrast", "Contrast", |i| i.contrast), row("fade", "Fade", |i| i.fade)],
    }
}

/// Layout viewports: the lock, and the scale the lock keeps.
fn viewport_group(c: &Ctx, vps: &[&Viewport]) -> Group {
    // A viewport without a usable view (a height or view height that isn't positive, or a
    // quotient that vanishes or overflows) has no scale to show.
    let shown = |v: &Viewport| Some(v.scale()).filter(|s| v.height > 0.0 && v.view_height > 0.0 && s.is_normal()).map_or(Value::Null, |s| json!(s));
    let values: Vec<Value> = vps.iter().map(|v| shown(v)).collect();
    let scales: Vec<f64> = values.iter().filter_map(Value::as_f64).collect();
    let (least, most) = scales.iter().fold((f64::INFINITY, 0.0_f64), |(least, most), s| (least.min(*s), most.max(*s)));
    // One scale when the least and the most are a rounding apart, whichever viewport is first
    // and however small they are; a viewport without a scale beside one with one varies.
    let alike = scales.is_empty() || scales.len() == values.len() && most - least <= 1e-12 * most;
    let mut scale = c.row("scale", "Viewport scale", Kind::Scale, values.into_iter().take(1));
    if !alike {
        (scale.varies, scale.value, scale.display) = (true, Value::Null, VARIES.to_string());
    }
    if vps.iter().any(|v| v.locked) {
        scale.editable = false;
        scale.note = Some("Viewport is locked".into());
    }
    Group { name: "Misc", rows: vec![c.row("locked", "Locked", Kind::Bool, vps.iter().map(|v| json!(v.locked))), scale] }
}

/// How a dimension style variable is entered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DimPropKind {
    Distance,
    Number,
    /// Degrees.
    Angle,
    Bool,
    /// Numbers with labels.
    Choice(&'static [(i64, &'static str)]),
    /// Decimal places 0–8.
    Precision,
    Color,
    TextStyle,
    /// A linetype name; "" (and "ByBlock") is ByBlock.
    Linetype,
    /// Hundredths of a millimetre, or -1 ByLayer, -2 ByBlock, -3 Default.
    Lineweight,
    /// An arrowhead name ("" is closed filled).
    Arrow,
    /// The decimal separator.
    Separator,
}

/// A dimension style variable as a Properties row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DimProp {
    /// The [`DimStyle`] field (camelCase), which is also the `properties.set` key.
    pub field: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub kind: DimPropKind,
    /// Shown in the Properties palette (the rest belong to the style dialog only).
    pub palette: bool,
}

const fn prop(field: &'static str, group: &'static str, label: &'static str, kind: DimPropKind) -> DimProp {
    DimProp { field, group, label, kind, palette: true }
}

const fn style_only(field: &'static str, group: &'static str, label: &'static str, kind: DimPropKind) -> DimProp {
    DimProp { field, group, label, kind, palette: false }
}

/// The groups dimension rows come in, in order (after Misc).
pub const DIM_GROUPS: &[&str] = &["Lines & Arrows", "Text", "Fit", "Primary Units", "Alternate Units", "Tolerances"];

const TEXT_POS_HOR: &[(i64, &str)] = &[(0, "Centered"), (1, "At Ext Line 1"), (2, "At Ext Line 2"), (3, "Over Ext Line 1"), (4, "Over Ext Line 2")];
const TEXT_POS_VERT: &[(i64, &str)] = &[(0, "Centered"), (1, "Above"), (2, "Outside"), (3, "JIS"), (4, "Below")];
const FIT: &[(i64, &str)] = &[(0, "Text and arrows"), (1, "Arrows"), (2, "Text"), (3, "Best fit")];
const TEXT_MOVE: &[(i64, &str)] = &[(0, "Keep dim line with text"), (1, "Move text, add leader"), (2, "Move text, no leader")];
const LINEAR_UNITS: &[(i64, &str)] =
    &[(1, "Scientific"), (2, "Decimal"), (3, "Engineering"), (4, "Architectural"), (5, "Fractional"), (6, "Windows desktop")];
const ALT_UNITS: &[(i64, &str)] = &[
    (1, "Scientific"),
    (2, "Decimal"),
    (3, "Engineering"),
    (4, "Architectural stacked"),
    (5, "Fractional stacked"),
    (6, "Architectural"),
    (7, "Fractional"),
    (8, "Windows desktop"),
];
const ANGLE_FORMAT: &[(i64, &str)] = &[(0, "Decimal degrees"), (1, "Degrees Minutes Seconds"), (2, "Gradians"), (3, "Radians")];
const FRACTION_FORMAT: &[(i64, &str)] = &[(0, "Horizontal stacking"), (1, "Diagonal stacking"), (2, "Not stacked")];
const TOL_POS: &[(i64, &str)] = &[(0, "Bottom"), (1, "Middle"), (2, "Top")];
const ARC_SYMBOL: &[(i64, &str)] = &[(0, "Before text"), (1, "Above text"), (2, "None")];

/// Every modeled dimension style variable as a row, grouped as AutoCAD's Properties palette
/// groups dimension properties. The rows not shown in the palette are style settings only.
pub const DIM_PROPS: &[DimProp] = &[
    // Lines & Arrows
    prop("arrowBlock1", "Lines & Arrows", "Arrow 1", DimPropKind::Arrow),
    prop("arrowBlock2", "Lines & Arrows", "Arrow 2", DimPropKind::Arrow),
    style_only("arrowBlock", "Lines & Arrows", "Arrowheads", DimPropKind::Arrow),
    prop("arrowSize", "Lines & Arrows", "Arrow size", DimPropKind::Distance),
    prop("tickSize", "Lines & Arrows", "Tick size", DimPropKind::Distance),
    prop("dimLineColor", "Lines & Arrows", "Dim line color", DimPropKind::Color),
    prop("dimLinetype", "Lines & Arrows", "Dim line linetype", DimPropKind::Linetype),
    prop("dimLineweight", "Lines & Arrows", "Dim line lineweight", DimPropKind::Lineweight),
    prop("dimLineExtend", "Lines & Arrows", "Dim line ext", DimPropKind::Distance),
    prop("suppressDim1", "Lines & Arrows", "Hide dim line 1", DimPropKind::Bool),
    prop("suppressDim2", "Lines & Arrows", "Hide dim line 2", DimPropKind::Bool),
    prop("extLineColor", "Lines & Arrows", "Ext line color", DimPropKind::Color),
    prop("extLinetype1", "Lines & Arrows", "Ext line 1 linetype", DimPropKind::Linetype),
    prop("extLinetype2", "Lines & Arrows", "Ext line 2 linetype", DimPropKind::Linetype),
    prop("extLineweight", "Lines & Arrows", "Ext line lineweight", DimPropKind::Lineweight),
    prop("extExtend", "Lines & Arrows", "Ext line ext", DimPropKind::Distance),
    prop("extOffset", "Lines & Arrows", "Ext line offset", DimPropKind::Distance),
    prop("fixedExt", "Lines & Arrows", "Ext line fixed", DimPropKind::Bool),
    prop("fixedExtLength", "Lines & Arrows", "Ext line length", DimPropKind::Distance),
    prop("suppressExt1", "Lines & Arrows", "Hide ext line 1", DimPropKind::Bool),
    prop("suppressExt2", "Lines & Arrows", "Hide ext line 2", DimPropKind::Bool),
    prop("centerMark", "Lines & Arrows", "Center mark size", DimPropKind::Distance),
    prop("jogAngle", "Lines & Arrows", "Jog angle", DimPropKind::Angle),
    prop("arcSymbol", "Lines & Arrows", "Arc length symbol", DimPropKind::Choice(ARC_SYMBOL)),
    style_only("leaderArrowBlock", "Lines & Arrows", "Leader arrow", DimPropKind::Arrow),
    style_only("baselineSpacing", "Lines & Arrows", "Baseline spacing", DimPropKind::Distance),
    // Text
    prop("textColor", "Text", "Text color", DimPropKind::Color),
    prop("textHeight", "Text", "Text height", DimPropKind::Distance),
    prop("textGap", "Text", "Text offset", DimPropKind::Distance),
    prop("textOutsideHorizontal", "Text", "Text outside align", DimPropKind::Bool),
    prop("textJust", "Text", "Text pos hor", DimPropKind::Choice(TEXT_POS_HOR)),
    prop("textAbove", "Text", "Text pos vert", DimPropKind::Choice(TEXT_POS_VERT)),
    prop("textStyle", "Text", "Text style", DimPropKind::TextStyle),
    prop("textInsideHorizontal", "Text", "Text inside align", DimPropKind::Bool),
    style_only("textVerticalPos", "Text", "Text vertical position", DimPropKind::Number),
    // Fit
    prop("forceLineInside", "Fit", "Dim line forced", DimPropKind::Bool),
    prop("suppressOutsideArrows", "Fit", "Suppress arrows", DimPropKind::Bool),
    prop("scale", "Fit", "Dim scale overall", DimPropKind::Number),
    prop("fit", "Fit", "Fit", DimPropKind::Choice(FIT)),
    prop("textInside", "Fit", "Text inside", DimPropKind::Bool),
    prop("textMove", "Fit", "Text movement", DimPropKind::Choice(TEXT_MOVE)),
    // Primary Units
    prop("decimalSeparator", "Primary Units", "Decimal separator", DimPropKind::Separator),
    prop("round", "Primary Units", "Dim roundoff", DimPropKind::Distance),
    prop("linearFactor", "Primary Units", "Dim scale linear", DimPropKind::Number),
    prop("linearUnit", "Primary Units", "Dim units", DimPropKind::Choice(LINEAR_UNITS)),
    prop("decimals", "Primary Units", "Precision", DimPropKind::Precision),
    prop("fractionFormat", "Primary Units", "Fraction format", DimPropKind::Choice(FRACTION_FORMAT)),
    prop("angularUnit", "Primary Units", "Angle format", DimPropKind::Choice(ANGLE_FORMAT)),
    prop("angularDecimals", "Primary Units", "Angle precision", DimPropKind::Precision),
    style_only("post", "Primary Units", "Prefix and suffix", DimPropKind::Number),
    style_only("zeroSuppression", "Primary Units", "Zero suppression", DimPropKind::Number),
    style_only("angularZeroSuppression", "Primary Units", "Angular zero suppression", DimPropKind::Number),
    // Alternate Units
    prop("alt", "Alternate Units", "Alt enabled", DimPropKind::Bool),
    prop("altUnit", "Alternate Units", "Alt format", DimPropKind::Choice(ALT_UNITS)),
    prop("altDecimals", "Alternate Units", "Alt precision", DimPropKind::Precision),
    prop("altFactor", "Alternate Units", "Alt scale factor", DimPropKind::Number),
    prop("altRound", "Alternate Units", "Alt round", DimPropKind::Number),
    style_only("altPost", "Alternate Units", "Alt prefix and suffix", DimPropKind::Number),
    style_only("altZeroSuppression", "Alternate Units", "Alt zero suppression", DimPropKind::Number),
    // Tolerances
    prop("tolerance", "Tolerances", "Tolerances", DimPropKind::Bool),
    prop("limits", "Tolerances", "Limits", DimPropKind::Bool),
    prop("tolPlus", "Tolerances", "Upper tolerance", DimPropKind::Number),
    prop("tolMinus", "Tolerances", "Lower tolerance", DimPropKind::Number),
    prop("tolDecimals", "Tolerances", "Tolerance precision", DimPropKind::Precision),
    prop("tolScale", "Tolerances", "Tolerance height", DimPropKind::Number),
    prop("tolJust", "Tolerances", "Tolerance pos vert", DimPropKind::Choice(TOL_POS)),
    style_only("tolZeroSuppression", "Tolerances", "Tolerance zero suppression", DimPropKind::Number),
];

/// The arrowheads drawn in code, by the DIMBLK name stored for them and their label.
pub const ARROWHEADS: &[(&str, &str)] = &[
    ("", "Closed filled"),
    ("_CLOSEDBLANK", "Closed blank"),
    ("_CLOSED", "Closed"),
    ("_DOT", "Dot"),
    ("_ARCHTICK", "Architectural tick"),
    ("_OBLIQUE", "Oblique"),
    ("_OPEN", "Open arrow"),
    ("_ORIGIN", "Origin indicator"),
    ("_ORIGIN2", "Origin indicator 2"),
    ("_OPEN90", "Right angle"),
    ("_OPEN30", "Open 30"),
    ("_DOTSMALL", "Dot small"),
    ("_DOTBLANK", "Dot blank"),
    ("_SMALL", "Small"),
    ("_BOXBLANK", "Box blank"),
    ("_BOXFILLED", "Box filled"),
    ("_DATUMBLANK", "Datum triangle"),
    ("_DATUMFILLED", "Datum triangle filled"),
    ("_INTEGRAL", "Integral"),
    ("_NONE", "None"),
];

/// The row for dimension style field `field`, if it has one.
pub fn dim_prop(field: &str) -> Option<&'static DimProp> {
    DIM_PROPS.iter().find(|p| p.field.eq_ignore_ascii_case(field))
}

/// The dimension style fields whose value is a linetype name ("" is ByBlock).
pub fn is_dim_linetype(field: &str) -> bool {
    matches!(field, "dimLinetype" | "extLinetype1" | "extLinetype2")
}

impl DimPropKind {
    /// The values a choice kind can take, with their labels (none for the other kinds; text
    /// styles are the drawing's).
    pub fn options(self) -> Vec<Choice> {
        match self {
            DimPropKind::Choice(list) => list.iter().map(|(v, l)| Choice::new(json!(v), *l)).collect(),
            DimPropKind::Precision => {
                (0..=8u8).map(|n| Choice::new(json!(n), if n == 0 { "0".into() } else { format!("0.{}", "0".repeat(usize::from(n))) })).collect()
            }
            DimPropKind::Lineweight => {
                let mut o = vec![Choice::new(json!(-2), "ByBlock"), Choice::new(json!(-1), "ByLayer"), Choice::new(json!(-3), "Default")];
                o.extend(Lineweight::STANDARD.iter().map(|w| Choice::new(json!(w), Lineweight::Mm100(*w).name())));
                o
            }
            DimPropKind::Arrow => ARROWHEADS.iter().map(|(v, l)| Choice::new(json!(v), *l)).collect(),
            DimPropKind::Separator => [(".", "Period"), (",", "Comma"), (" ", "Space")].iter().map(|(v, l)| Choice::new(json!(v), *l)).collect(),
            _ => Vec::new(),
        }
    }

    fn row_kind(self, c: &Ctx) -> (Kind, Vec<Choice>) {
        match self {
            DimPropKind::Distance => (Kind::Distance, Vec::new()),
            DimPropKind::Number => (Kind::Number, Vec::new()),
            DimPropKind::Angle => (Kind::Angle, Vec::new()),
            DimPropKind::Bool => (Kind::Bool, Vec::new()),
            DimPropKind::Color => (Kind::Color, Vec::new()),
            DimPropKind::TextStyle => (Kind::TextStyle, c.text_styles()),
            DimPropKind::Linetype => (Kind::Linetype, Vec::new()),
            DimPropKind::Choice(_) | DimPropKind::Precision | DimPropKind::Lineweight | DimPropKind::Arrow | DimPropKind::Separator => {
                (Kind::Choice, self.options())
            }
        }
    }
}

/// The unit field (`linearUnit`, `altUnit`, or `angularUnit`) that decides how precision property
/// `p` is formatted, if `p` is a precision.
fn precision_unit_field(p: &DimProp) -> Option<&'static str> {
    if p.kind != DimPropKind::Precision {
        return None;
    }
    match p.field {
        "angularDecimals" => Some("angularUnit"),
        "altDecimals" => Some("altUnit"),
        _ => Some("linearUnit"),
    }
}

fn linear_precision_options(unit: i64) -> Vec<Choice> {
    (0..=8u8)
        .map(|n| {
            let label = match unit {
                // Architectural: feet, whole inches, and binary inch fractions (1/2^n").
                4 => {
                    if n == 0 {
                        "0'-0\"".into()
                    } else {
                        format!("0'-0 1/{}\"", 1u16 << n)
                    }
                }
                // Fractional: whole units and binary fractions (1/2^n).
                5 => {
                    if n == 0 {
                        "0".into()
                    } else {
                        format!("0 1/{}", 1u16 << n)
                    }
                }
                // Scientific (1), Engineering (3), Decimal (2), and Windows desktop (6, 8).
                _ => units::format_distance(0.0, unit, i64::from(n)),
            };
            Choice::new(json!(n), label)
        })
        .collect()
}

/// The angular precisions as samples the way the dimension writes them: `cadcraft_render`'s
/// DIMAUNIT/DIMADEC formatter with zero suppression off (DMS shows whole seconds only).
fn angular_precision_options(unit: i64) -> Vec<Choice> {
    let unit = u8::try_from(unit).unwrap_or(0);
    (0..=8u8).map(|n| Choice::new(json!(n), cadcraft_render::units::format_angle(0.0, unit, n, 0))).collect()
}

/// The labels of the nine precisions in a unit format, as [`dim_options`] lists them for a style:
/// a DIMAUNIT format when `angular`, else a LUNITS one. The palette's quick Precision row and the
/// Precision shortcut menu list them for the selected dimension's unit.
pub fn precision_labels(unit: i64, angular: bool) -> Vec<String> {
    (if angular { angular_precision_options(unit) } else { linear_precision_options(unit) }).into_iter().map(|o| o.label).collect()
}

/// The choices a dimension style property offers given the style's current values: precision
/// options follow the unit format (`linearUnit` for primary and tolerance precision, `altUnit`
/// for alternate precision, `angularUnit` for angular precision); other kinds use
/// [`DimPropKind::options`].
pub fn dim_options(p: &DimProp, st: &Value) -> Vec<Choice> {
    if p.kind != DimPropKind::Precision {
        return p.kind.options();
    }
    match p.field {
        "angularDecimals" => angular_precision_options(st.get("angularUnit").and_then(Value::as_i64).unwrap_or(0)),
        "altDecimals" => {
            let alt = st.get("altUnit").and_then(Value::as_i64).unwrap_or(2);
            // DIMALTU 6 and 7 are architectural and fractional without stacking; 8 is decimal.
            let unit = match alt {
                1..=5 => alt,
                6 => 4,
                7 => 5,
                _ => 2,
            };
            linear_precision_options(unit)
        }
        _ => linear_precision_options(st.get("linearUnit").and_then(Value::as_i64).unwrap_or(2)),
    }
}

/// `name` normalized as the renderer reads arrowhead names ("_DOT", "dot" and "Dot" alike).
fn arrow_key(name: &str) -> String {
    name.trim().trim_start_matches('_').chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

/// A dimension style field's value as the row shows and `properties.set` takes it: a color's
/// name, ByBlock for an empty linetype, and the arrowhead an empty per-end arrowhead draws.
pub fn dim_value(p: &DimProp, st: &Value) -> Value {
    let v = st.get(p.field).cloned().unwrap_or(Value::Null);
    match p.kind {
        DimPropKind::Color => serde_json::from_value::<cadcraft_color::Color>(v).map(|c| json!(c.name())).unwrap_or(Value::Null),
        DimPropKind::Linetype => match v.as_str() {
            Some("") | None => json!("ByBlock"),
            Some(_) => v,
        },
        DimPropKind::Arrow => {
            // Per-end arrowheads left empty use DIMBLK (an empty leader arrowhead is closed filled).
            let name = v.as_str().filter(|s| !s.is_empty() || !matches!(p.field, "arrowBlock1" | "arrowBlock2")).map(str::to_string);
            let name = name.unwrap_or_else(|| st.get("arrowBlock").and_then(Value::as_str).unwrap_or_default().to_string());
            // A drawn arrowhead reads as its standard name; a block of the user's stays as it is.
            match ARROWHEADS.iter().find(|(n, _)| arrow_key(n) == arrow_key(&name) || (n.is_empty() && arrow_key(&name) == "closedfilled")) {
                Some((n, _)) => json!(n),
                None => json!(name),
            }
        }
        _ => v,
    }
}

/// Whether dimension `dm` overrides style field `field`.
fn overrides(dm: &Dimension, field: &str) -> bool {
    has_override(&dm.overrides, field)
}

/// Whether a dimension's or leader's own overrides `o` hold style field `field`, under any spelling.
fn has_override(o: &serde_json::Map<String, Value>, field: &str) -> bool {
    o.keys().any(|k| DimStyle::field_name(k) == Some(field))
}

/// The prefix and suffix of a DIMPOST/DIMAPOST template: around `<>`, or the whole template
/// as a suffix when it has no `<>` (as the renderer reads it).
pub fn split_post(template: &str) -> (String, String) {
    match template.split_once("<>") {
        Some((pre, post)) => (pre.to_string(), post.to_string()),
        None => (String::new(), template.to_string()),
    }
}

/// A DIMPOST/DIMAPOST template from a prefix and a suffix.
pub fn join_post(prefix: &str, suffix: &str) -> String {
    if prefix.is_empty() { suffix.to_string() } else { format!("{prefix}<>{suffix}") }
}

/// The measurement as the dimension writes it (its own units and precision), in paper space
/// (`paper`) or model space.
fn measurement_text(dm: &Dimension, st: &DimStyle, meas: f64, paper: bool) -> String {
    match dm.kind {
        // As the renderer writes angles: DIMAUNIT, DIMADEC, and DIMAZIN's leading and trailing zeros.
        DimKind::Angular | DimKind::Angular3P => {
            cadcraft_render::units::format_angle(meas, st.angular_unit, st.angular_decimals, (st.angular_zero_suppression & 3) * 4)
        }
        _ => cadcraft_render::format_linear_value(meas, &DimStyle { linear_factor: st.linear_factor_in(paper), ..st.clone() }),
    }
}

/// A leader's arrowhead: whether it has one, and its size (the leader's own, else its style's).
fn leader_group(c: &Ctx, leaders: &[&Leader]) -> Group {
    let mut rows = vec![c.row("arrow", "Arrow", Kind::Bool, leaders.iter().map(|l| json!(l.arrow)))];
    if let Some(p) = dim_prop("arrowSize") {
        let size = |l: &&Leader| json!(c.d.dim_style(&l.style).cloned().unwrap_or_default().with_overrides(&l.overrides).arrow_size);
        let overridden = leaders.iter().any(|l| has_override(&l.overrides, p.field));
        rows.push(c.row(p.field, p.label, Kind::Distance, leaders.iter().map(size)).overridden_if(overridden));
    }
    Group { name: "Lines & Arrows", rows }
}

fn dimension_groups(c: &Ctx, ents: &[&Entity], dims: &[&Dimension]) -> Vec<Group> {
    let styles: Vec<DimStyle> = dims.iter().map(|dm| c.d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides)).collect();
    let values: Vec<Value> = styles.iter().map(|st| serde_json::to_value(st).unwrap_or(Value::Null)).collect();
    // Measurement and text position need each dimension's geometry.
    let paper: Vec<bool> = ents.iter().map(|e| c.d.space_of(e.handle).is_some_and(|s| s.is_paper())).collect();
    let geometry: Option<Vec<cadcraft_render::DimGeometry>> =
        (dims.len() <= GEOMETRY_CAP).then(|| dims.iter().zip(&paper).map(|(dm, p)| cadcraft_render::dimension_in_space(c.d, dm, *p)).collect());
    let mut groups = vec![Group {
        name: "Misc",
        rows: vec![
            c.choice("dimStyle", "Dim style", Kind::DimStyle, c.dim_styles(), dims.iter().map(|dm| json!(dm.style))).quick(),
            annotative(c, ents),
        ],
    }];
    for &name in DIM_GROUPS {
        let mut rows: Vec<Row> = Vec::new();
        for p in DIM_PROPS.iter().filter(|p| p.group == name && p.palette) {
            let (kind, options) = if let Some(unit_field) = precision_unit_field(p)
                && let Some(first_style) = values.first()
                && values.iter().all(|v| v.get(unit_field) == first_style.get(unit_field))
            {
                (Kind::Choice, dim_options(p, first_style))
            } else {
                p.kind.row_kind(c)
            };
            let mut r = c.choice(p.field, p.label, kind, options, values.iter().map(|v| dim_value(p, v)));
            r.overridden = dims.iter().any(|dm| overrides(dm, p.field));
            if p.field == "textHeight" {
                fixed_height(c, &mut r, &styles);
            }
            rows.push(r);
        }
        match name {
            "Text" => {
                let (xs, ys): (Vec<Value>, Vec<Value>) = match &geometry {
                    Some(g) => g.iter().map(|g| (json!(g.text_pos.x), json!(g.text_pos.y))).unzip(),
                    None => (vec![Value::Null, json!(VARIES)], vec![Value::Null, json!(VARIES)]),
                };
                rows.push(c.row("textPositionX", "Text position X", Kind::Distance, xs));
                rows.push(c.row("textPositionY", "Text position Y", Kind::Distance, ys));
                rows.push(c.row("textRotation", "Text rotation", Kind::Angle, dims.iter().map(|dm| json!(dm.text_rotation.to_degrees()))));
                let measured: Vec<(Value, String)> = match &geometry {
                    Some(g) => g
                        .iter()
                        .zip(dims)
                        .zip(&styles)
                        .zip(&paper)
                        .map(|(((g, dm), st), p)| {
                            let angular = matches!(dm.kind, DimKind::Angular | DimKind::Angular3P);
                            (json!(if angular { g.measurement.to_degrees() } else { g.measurement }), measurement_text(dm, st, g.measurement, *p))
                        })
                        .collect(),
                    None => vec![(Value::Null, String::new()), (json!(VARIES), String::new())],
                };
                // A length, or an angle in degrees, shown as the dimension writes it.
                let mut m = c.row("measurement", "Measurement", Kind::Number, measured.iter().map(|(v, _)| v.clone())).read_only().quick();
                let shown = measured.first().map(|(_, s)| s.clone()).unwrap_or_default();
                // Equal measurements written differently (units, precision) vary too.
                if measured.iter().any(|(_, s)| *s != shown) {
                    (m.value, m.varies, m.display) = (Value::Null, true, VARIES.to_string());
                } else if !m.varies {
                    m.display = shown;
                }
                rows.push(m);
                rows.push(c.row("textOverride", "Text override", Kind::Text, dims.iter().map(|dm| json!(dm.text))).quick());
            }
            "Primary Units" => {
                let (pre, suf): (Vec<Value>, Vec<Value>) = styles.iter().map(|st| split_post(&st.post)).map(|(p, s)| (json!(p), json!(s))).unzip();
                let at = rows.iter().position(|r| r.key == "round").unwrap_or(rows.len());
                // Prefix and suffix are DIMPOST's two halves: overridden with it, and reset with it.
                let posted = dims.iter().any(|dm| overrides(dm, "post"));
                rows.insert(at, c.row("prefix", "Dim prefix", Kind::Text, pre).overridden_if(posted));
                let at = rows.iter().position(|r| r.key == "linearUnit").unwrap_or(rows.len());
                rows.insert(at, c.row("suffix", "Dim suffix", Kind::Text, suf).overridden_if(posted));
            }
            "Alternate Units" => {
                let (pre, suf): (Vec<Value>, Vec<Value>) =
                    styles.iter().map(|st| split_post(&st.alt_post)).map(|(p, s)| (json!(p), json!(s))).unzip();
                let posted = dims.iter().any(|dm| overrides(dm, "altPost"));
                rows.push(c.row("altPrefix", "Alt prefix", Kind::Text, pre).overridden_if(posted));
                rows.push(c.row("altSuffix", "Alt suffix", Kind::Text, suf).overridden_if(posted));
            }
            _ => {}
        }
        groups.push(Group { name, rows });
    }
    groups
}

/// Equal values, numbers to 12 significant digits, as the palette compares them: float noise
/// (7 and 7.0000000000001, or 1.2e-16 next to zero) is no difference, while values the display
/// rounds alike (7 and 7.000001) still differ.
fn same(a: &Value, b: &Value) -> bool {
    fn tag(v: f64) -> String {
        let v = if v.abs() < 1e-12 { 0.0 } else { v };
        format!("{:.11e}", v + 0.0)
    }
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => tag(x) == tag(y),
            _ => x == y,
        },
        _ => a == b,
    }
}

/// A fixed-height text style decides the dimension text height whatever DIMTXT says (as in
/// AutoCAD); the row says so instead of taking edits that change nothing.
fn fixed_height(c: &Ctx, r: &mut Row, styles: &[DimStyle]) {
    let fixed: Vec<Option<(&str, f64)>> = styles
        .iter()
        .map(|st| c.d.text_style(&st.text_style).filter(|ts| ts.height > 0.0 && ts.height.is_finite()).map(|ts| (ts.name.as_str(), ts.height)))
        .collect();
    let Some(&Some((name, h))) = fixed.iter().find(|f| f.is_some()) else { return };
    if fixed.iter().all(|f| *f == Some((name, h))) {
        r.value = json!(h);
        r.varies = false;
        r.display = c.distance(h);
        r.editable = false;
        r.note =
            Some(format!("Set by text style \"{name}\", which has a fixed height. Give the style a height of 0 to use the dimension text height."));
    } else {
        // Each dimension's text is its style's fixed height or its own DIMTXT.
        let heights: Vec<f64> = fixed.iter().zip(styles).map(|(f, st)| f.map_or(st.text_height, |(_, h)| h)).collect();
        let first = heights.first().copied().unwrap_or_default();
        if heights.iter().all(|h| *h == first) {
            (r.value, r.varies, r.display) = (json!(first), false, c.distance(first));
        } else {
            (r.value, r.varies, r.display) = (Value::Null, true, VARIES.to_string());
        }
        r.editable = fixed.iter().any(Option::is_none);
        r.note = Some("Some of these dimensions take their text height from a fixed-height text style.".into());
    }
}
