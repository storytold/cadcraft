use super::cmd;

/// Options and values the interactive commands remember for the rest of the session, offered as
/// the `<default>` the next time they ask (as AutoCAD does). Values AutoCAD keeps in a drawing
/// system variable (HPNAME, OFFSETDIST, FILLETRAD, CHAMFERA, POLYSIDES…) live in the drawing
/// header instead. Drawing commands called with JSON use their own parameter defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct LastUsed {
    /// HATCH/GRADIENT starts at "Select objects" instead of "Pick internal point".
    pub hatch_select: bool,
    /// HPSPACE: line spacing for user-defined hatches.
    pub hatch_spacing: f64,
    /// HPDOUBLE: whether user-defined hatches have a second family of lines.
    pub hatch_double: bool,
    /// POLYGON: circumscribed about the circle (the `C` option) instead of inscribed.
    pub polygon_circumscribed: bool,
    /// ROTATE angle (radians).
    pub rotate_angle: f64,
    /// SCALE factor.
    pub scale_factor: f64,
    /// TXT2MTXT's Settings.
    pub txt2mtxt: cmd::Txt2MtxtOptions,
    /// TCIRCLE's frames.
    pub text_frames: cmd::FrameOptions,
    /// TEXTMASK's type, colour and offset.
    pub text_mask: cmd::MaskOptions,
    /// MATCHPROP Settings: the properties it copies.
    pub matchprop: cmd::MatchProps,
    /// MLEADER placement order and Options.
    pub mleader: MLeaderOptions,
    /// MLEADER's block content name (Options > Content type > Block).
    pub mleader_block: String,
    /// BREAKLINE's Block, Size and Extension.
    pub breakline: cmd::BreaklineOptions,
    /// -ARRAY's type: Polar instead of Rectangular.
    pub classic_array_polar: bool,
    /// RECTANG's chamfer, fillet, width, elevation, thickness and rotation.
    pub rectang: RectangModes,
    /// QLEADER's Settings (the Leader Settings dialog) and the annotation it reuses.
    pub qleader: QLeaderSettings,
}

impl Default for LastUsed {
    fn default() -> Self {
        LastUsed {
            hatch_select: false,
            hatch_spacing: 1.0,
            hatch_double: false,
            polygon_circumscribed: false,
            rotate_angle: 0.0,
            scale_factor: 1.0,
            txt2mtxt: cmd::Txt2MtxtOptions::default(),
            text_frames: cmd::FrameOptions::default(),
            text_mask: cmd::MaskOptions::default(),
            matchprop: cmd::MatchProps::default(),
            mleader: MLeaderOptions::default(),
            mleader_block: String::new(),
            breakline: cmd::BreaklineOptions::default(),
            classic_array_polar: false,
            rectang: RectangModes::default(),
            qleader: QLeaderSettings::default(),
        }
    }
}

/// The modes RECTANG keeps from one rectangle to the next, as AutoCAD 2024 does. Chamfer and
/// fillet exclude each other: setting one clears the other.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectangModes {
    /// First and second chamfer distances.
    pub chamfer: (f64, f64),
    pub fillet: f64,
    pub width: f64,
    pub elevation: f64,
    pub thickness: f64,
    /// Radians from the X axis of the current UCS.
    pub rotation: f64,
}

/// Which part of a multileader MLEADER places first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LeaderOrder {
    #[default]
    Arrowhead,
    Landing,
    Content,
}

/// The MLEADER placement order and the values set at its Options prompt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MLeaderOptions {
    pub order: LeaderOrder,
    /// Maximum points of the leader line (2..=64).
    pub max_points: usize,
    /// First and second angle constraints (radians; 0 = free).
    pub angles: [f64; 2],
    /// Draw the landing line (dogleg).
    pub landing: bool,
    /// Ask for multiline text content (Content type None turns it off).
    pub content: bool,
    /// Leader lines: straight, spline, or none (content only).
    pub leader_type: LeaderType,
    /// The content is a block (`LastUsed::mleader_block`) instead of multiline text.
    pub block: bool,
    /// The block's extents centre (not its insertion point) sits at the end of the landing.
    pub block_center: bool,
}

/// MLEADER's leader line type (Options > Leader type).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LeaderType {
    #[default]
    Straight,
    Spline,
    None,
}

impl Default for MLeaderOptions {
    fn default() -> Self {
        MLeaderOptions {
            order: LeaderOrder::Arrowhead,
            max_points: 2,
            angles: [0.0; 2],
            landing: true,
            content: true,
            leader_type: LeaderType::Straight,
            block: false,
            block_center: true,
        }
    }
}

/// What QLEADER puts at the end of its leader (the Annotation tab's Annotation Type).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QLeaderAnnotation {
    #[default]
    MText,
    /// A copy of a text or multiline text.
    Copy,
    /// A feature control frame, asked as TOLERANCE asks it at the command line.
    Tolerance,
    /// A block reference, asked as LEADER asks for one.
    Block,
    None,
}

/// Annotation Reuse: Next keeps the next annotation made and turns into Current, which gives every
/// later leader that annotation without asking for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QLeaderReuse {
    #[default]
    None,
    Next,
    Current,
}

/// Where the leader meets its multiline text (the Attachment tab), for text on either side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QLeaderAttach {
    TopOfTopLine,
    MiddleOfTopLine,
    MiddleOfText,
    MiddleOfBottomLine,
    BottomOfBottomLine,
}

impl QLeaderAttach {
    /// Every attachment, in the order the dialog lists them.
    pub const ALL: [QLeaderAttach; 5] = [
        QLeaderAttach::TopOfTopLine,
        QLeaderAttach::MiddleOfTopLine,
        QLeaderAttach::MiddleOfText,
        QLeaderAttach::MiddleOfBottomLine,
        QLeaderAttach::BottomOfBottomLine,
    ];
}

/// QLEADER's settings, kept for the session: Autodesk's pages on the Leader Settings dialog don't
/// say where AutoCAD keeps them, so they are not saved with the drawing. The defaults are what
/// QLEADER did before its settings could change (#2740).
#[derive(Clone, Debug, PartialEq)]
pub struct QLeaderSettings {
    pub annotation: QLeaderAnnotation,
    /// MText: ask for the text width (otherwise the width is 0).
    pub prompt_width: bool,
    /// MText: left-justified text even when the leader runs left.
    pub left_justify: bool,
    pub reuse: QLeaderReuse,
    pub spline: bool,
    /// The leader's arrowhead: `None` for the dimension style's leader arrowhead, or a DIMLDRBLK
    /// value: an arrowhead name from [`crate::properties::ARROWHEADS`] ("_NONE" draws none) or the
    /// name of a block in the drawing.
    pub arrowhead: Option<String>,
    /// Number of Points: the leader points asked before the annotation; `None` for No Limit
    /// (points until Enter).
    pub max_points: Option<usize>,
    /// First and second segment angle constraints (radians; 0 = any angle), as MLEADER's.
    pub angles: [f64; 2],
    /// Where the text meets the leader when the text is on the left and on the right.
    pub attach_left: QLeaderAttach,
    pub attach_right: QLeaderAttach,
    /// Underline the bottom line of the text.
    pub underline: bool,
    /// The annotation Reuse Next kept, given by Reuse Current.
    pub reused: Option<QLeaderReused>,
}

impl Default for QLeaderSettings {
    fn default() -> Self {
        QLeaderSettings {
            annotation: QLeaderAnnotation::MText,
            prompt_width: true,
            left_justify: false,
            reuse: QLeaderReuse::None,
            spline: false,
            arrowhead: None,
            max_points: Some(3),
            angles: [0.0; 2],
            attach_left: QLeaderAttach::MiddleOfBottomLine,
            attach_right: QLeaderAttach::MiddleOfTopLine,
            underline: false,
            reused: None,
        }
    }
}

/// An annotation QLEADER keeps for Reuse Current.
#[derive(Clone, Debug, PartialEq)]
pub enum QLeaderReused {
    /// Multiline text: its lines and width.
    MText { lines: Vec<String>, width: f64 },
    /// A copied text: its contents, height, width and style.
    Copy(cadcraft_doc::MText),
    /// A feature control frame's contents.
    Tolerance(String),
    /// A block reference: its name, where it was inserted from the leader's end, its scales and
    /// rotation.
    Block { name: String, offset: cadcraft_geom::Vec2, scale: cadcraft_geom::Vec2, rotation: f64 },
}
