//! Interactive commands: prompts, inputs and the command-line coordinate grammar.

use cadcraft_doc::{Drawing, EntityKind, Handle};
use cadcraft_geom::{Mat3, Vec2, Vec3};
use serde::Serialize;

use crate::{Result, Session};

/// What the current prompt accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Accept {
    pub point: bool,
    pub number: bool,
    pub text: bool,
    pub select: bool,
    /// Enter is meaningful (ends the command or takes the default).
    pub enter: bool,
}

impl Accept {
    pub const POINT: Accept = Accept { point: true, number: false, text: false, select: false, enter: true };
    pub const POINT_OR_NUMBER: Accept = Accept { point: true, number: true, text: false, select: false, enter: true };
    pub const NUMBER: Accept = Accept { point: false, number: true, text: false, select: false, enter: true };
    pub const TEXT: Accept = Accept { point: false, number: false, text: true, select: false, enter: true };
    pub const SELECT: Accept = Accept { point: true, number: false, text: false, select: true, enter: true };
}

/// Prompts that ask for one of their keywords, which AutoCAD 2024 writes without "or" before them:
/// "Enter an option [?/Make/Set/…]:", "Enter layout option [Copy/Delete/…/?] <set>:", "New color
/// [Truecolor/COlorbook] <BYLAYER>:". A prompt asking for something else besides its keywords has
/// it: "Enter block name or [?]:", "Specify insertion base point or [Basepoint/…]:". Read from
/// AutoCAD's command line over measured runs, where no prompt was written both ways.
const NO_OR: &[&str] = &[
    "Bring to front",
    "Calculate rectangle dimensions based on",
    "Choose mode for selected object conversion",
    "Create annotative block",
    "Enter a configuration option",
    "Enter a copy mode option",
    "Enter a plotting preference",
    "Enter an annotation option",
    "Enter an option",
    "Enter an option to change",
    "Enter attribute visibility setting",
    "Enter join type",
    "Enter justification",
    "Enter layout option",
    "Enter leader format option",
    "Enter line spacing type",
    "Enter object ordering option",
    "Enter option",
    "Enter polyline linetype generation option",
    "Enter property to change",
    "Enter states to change",
    "Enter the type of array",
    "Enter type of unused objects to purge",
    "Enter viewport arrangement",
    "Explode block",
    "New color",
    "Orient relative to sheet in paper space viewports",
    "Select a content type",
    "Select a leader type",
    "Use landing",
    "Viewport View Locking",
];

/// A prompt shown on the command line.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub message: String,
    /// Keyword options, written with their shortcut letters capitalised (e.g. "Undo", "Close").
    pub keywords: Vec<String>,
    pub default: Option<String>,
    pub accept: Accept,
    /// Rubber-band origin (for direct distance entry, ortho and polar).
    pub base: Option<Vec2>,
    /// The command resolves deferred tangent/perpendicular snaps ([`Input::Deferred`]) at this
    /// prompt (a point with no base yet, e.g. the first point of a line; with a base, only
    /// tangents, e.g. a circle's radius). Elsewhere a deferred pick arrives as the plain point it
    /// was picked at.
    pub deferred: bool,
    /// The base is a rectangle's first corner (ZOOM Window, PLOTWINDOW, RECTANG, ARRAYRECT's unit
    /// cell, MTEXT): ortho does not bend the opposite corner, so the rectangle keeps its area.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub corner: bool,
    /// Dynamic Input asks for this point as X and Y, whatever DYNPIFORMAT says: a rectangle's size
    /// (RECTANG's other corner), as the reference application does.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub xy: bool,
    /// The grip this prompt stretches (one hot grip at the STRETCH prompt), as (object, grip
    /// index): Dynamic Input shows its dimensions ([`crate::grip_dims`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grip: Option<(Handle, usize)>,
    /// A visual chooser the UI can show for this prompt; a choice made in it is entered as
    /// [`Input::Text`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picker: Option<Picker>,
    /// Shown as written, without keywords, a default or a colon added: an AutoLISP `get…`
    /// prompt (the routine writes all of it).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub raw: bool,
    /// The prompt asks for a distance from `base` (a radius, a diameter, a length), and a point
    /// answers with its distance from it: Dynamic Input shows one distance field instead of the
    /// pointer boxes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub distance: bool,
    /// The prompt picks one object whatever it says: an AutoLISP `entsel`/`nentsel`, whose message
    /// the routine writes, so it cannot be read for the word "Select" (#1598).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub picks_one: bool,
    /// The value asked for is an angle about the base (a rotation grip): Dynamic Input shows one
    /// angle box, with the command's live value ([`Interactive::live_value`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub angle: bool,
    /// The value asked for is a scale factor about the base (SCALE): Dynamic Input shows one
    /// number box holding the command's live factor ([`Interactive::live_factor`]) instead of the
    /// pointer boxes, which would offer a distance and an angle the factor has no use for (#3788).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub factor: bool,
    /// With [`Prompt::factor`]: the width and height of what is being scaled (the selection's
    /// extents along the world axes), which Dynamic Input shows multiplied by the factor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub factor_size: Option<[f64; 2]>,
    /// With [`Prompt::factor`]: the distance from the base that gives a factor of 1 when a point
    /// is dragged, picked or typed (the reLative option of SCALE, grip SCALE and MOCORO's Scale), which the UI marks with a circle
    /// about the base. Without it, a point's factor is its distance from the base.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub factor_unit: Option<f64>,
    /// The prompt takes a block's name as well as its keywords: a Greek word that is an existing
    /// block's name is that block, not a keyword read from its Latin keys.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub takes_block: bool,
    /// The prompt asks for a name, or a list of them, where Space ends the input: a name with
    /// spaces is typed in double quotes (`"Wall Exit",Doors`), as in a script. The quotes are not
    /// part of the name. A name that is empty, holds a comma, begins or ends with a space, or is
    /// followed by text other than a comma is not read so: it is taken as typed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub quoted_names: bool,
    /// The prompt asks for a free text and has keywords too: a line of a script is one answer to it,
    /// spaces included, as it is at a prompt for free text without keywords.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub whole_line: bool,
    /// Asks for one name or file name, which a script or a typed line may give in double quotes so
    /// that it can hold spaces: the quote opens the input, or follows `*` or `name=`, and the next
    /// quote closes it at the end or before a space. Further answers can follow a closed quote on
    /// the same line, including when the prompt is already open. Quotes elsewhere are part of the
    /// name. A LISP routine's strings are taken as they are.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub quoted_name: bool,
    /// The point asked for is a displacement: a vector along the current UCS's axes, not a place
    /// (the Displacement option of MOVE, COPY and STRETCH). A typed point is read as that vector
    /// ([`crate::Session::parse_typed_displacement`]); a picked one is the world point it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub displacement: bool,
    /// The point asked for is on a sheet that is not on screen: coordinates typed are the sheet's,
    /// whatever UCS the space on screen has.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub off_screen: bool,
    /// The bare word `tt` is temporary tracking although it also abbreviates one of the keywords
    /// (ARC's `Ttr`, which `t` and `ttr` still reach): scripts written before the keyword
    /// existed keep working.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tt_tracks: bool,
}

/// Parse `@distance<angle` (relative polar), returning `(distance, angle in radians)`. The
/// world-relative forms `@*distance<angle` and `*@distance<angle` measure the angle in the WCS.
/// Returns `None` for any other form.
pub fn parse_polar_text(text: &str, angles: &crate::units::AngleSettings) -> Option<(f64, f64)> {
    let t = text.trim();
    let (mut world, t) = match t.strip_prefix('*') {
        Some(r) => (true, r.trim_start()),
        None => (false, t),
    };
    let body = t.strip_prefix('@')?.trim(); // relative form only
    let body = match body.strip_prefix('*') {
        Some(r) => {
            world = true;
            r.trim_start()
        }
        None => body,
    };
    let angles = if world { angles.world() } else { *angles };
    let (d, a) = body.split_once('<')?;
    // Read as `parse_point_in` reads it, fractions (`1/2`) included.
    let dist = crate::units::parse_distance(d)?;
    // The direction `@d<a` draws along, as `parse_point_in` reads it (ANGBASE, ANGDIR and the
    // UCS applied): a world angle.
    let a = a.trim();
    let angle = if a.starts_with('<') { angles.direction(&format!("<{a}"))? } else { angles.direction(a)? };
    (dist.is_finite() && angle.is_finite()).then_some((dist, angle))
}

/// A visual chooser for a prompt ([`Prompt::picker`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Picker {
    /// A hatch pattern by name (see [`crate::pattern_choices`]); holds the current pattern.
    HatchPattern(String),
}

impl Prompt {
    pub fn new(message: impl Into<String>, accept: Accept) -> Self {
        Prompt { message: message.into(), accept, ..Default::default() }
    }
    /// The grip being stretched (the `grip` field).
    pub fn grip(mut self, g: (Handle, usize)) -> Self {
        self.grip = Some(g);
        self
    }
    /// An angle about the base is asked for (the `angle` field).
    pub fn angle(mut self) -> Self {
        self.angle = true;
        self
    }
    /// A scale factor about the base is asked for (the `factor` field), for objects whose extents
    /// are `size` (width, height) when known (the `factor_size` field).
    pub fn factor(mut self, size: Option<[f64; 2]>) -> Self {
        self.factor = true;
        self.factor_size = size;
        self
    }
    /// The distance from the base that gives a factor of 1 (the `factor_unit` field).
    pub fn factor_unit(mut self, r: Option<f64>) -> Self {
        self.factor_unit = r;
        self
    }
    /// The visual chooser the UI can show (the `picker` field).
    pub fn picker(mut self, p: Picker) -> Self {
        self.picker = Some(p);
        self
    }
    /// Asks for names that may be typed in double quotes (the `quoted_names` field).
    pub fn quoted_names(mut self) -> Self {
        self.quoted_names = true;
        self
    }
    /// Takes a line of a script as one answer in spite of its keywords (the `whole_line` field).
    pub fn whole_line(mut self) -> Self {
        self.whole_line = true;
        self
    }
    /// Asks for one name or file name that may be typed in double quotes (the `quoted_name` field).
    pub fn quoted_name(mut self) -> Self {
        self.quoted_name = true;
        self
    }
    /// Takes a block's name besides its keywords (the `takes_block` field).
    pub fn takes_block(mut self) -> Self {
        self.takes_block = true;
        self
    }
    /// The point is a displacement vector (the `displacement` field).
    pub fn displacement(mut self) -> Self {
        self.displacement = true;
        self
    }
    /// The point is on a sheet that may not be on screen (the `off_screen` field).
    pub fn off_screen(mut self, on: bool) -> Self {
        self.off_screen = on;
        self
    }
    /// Bare `tt` stays temporary tracking (the `tt_tracks` field).
    pub fn tt_tracks(mut self) -> Self {
        self.tt_tracks = true;
        self
    }
    pub fn kw(mut self, k: &[&str]) -> Self {
        self.keywords = k.iter().map(ToString::to_string).collect();
        self
    }
    pub fn base(mut self, p: Vec2) -> Self {
        self.base = Some(p);
        self
    }
    pub fn base_opt(mut self, p: Option<Vec2>) -> Self {
        self.base = p;
        self
    }
    /// The base is a window's first corner (the `corner` field).
    pub fn corner(mut self, p: Vec2) -> Self {
        self.base = Some(p);
        self.corner = true;
        self
    }
    /// Dynamic Input asks for X and Y (the `xy` field).
    pub fn xy(mut self) -> Self {
        self.xy = true;
        self
    }
    /// Asks for a distance from the base (the `distance` field).
    pub fn distance(mut self) -> Self {
        self.distance = true;
        self
    }
    /// Accept deferred tangent/perpendicular snaps (the `deferred` field).
    pub fn deferred(mut self) -> Self {
        self.deferred = true;
        self
    }
    pub fn default(mut self, d: impl Into<String>) -> Self {
        self.default = Some(d.into());
        self
    }
    /// The prompt picks objects: a "Select objects" prompt, one that says it picks a single object
    /// ([`Prompt::picks_one`]), or a point prompt whose click selects one ("Select object to
    /// offset", "Select first line"…, the commands that pick a single object themselves). The UI
    /// shows the pick box there. The wording is only read where the engine wrote it: a routine
    /// writes its own message (`raw`), which may open with "Select" and still ask for a point,
    /// and says through `picks_one` when it picks instead (#1635 review).
    pub fn picks_objects(&self) -> bool {
        self.picks_one || self.accept.select || (self.accept.point && !self.raw && self.message.starts_with("Select"))
    }
    /// "Specify next point or [Undo/Close] <default>:".
    pub fn display(&self) -> String {
        if self.raw {
            return self.message.trim_matches(['\n', '\r']).to_string();
        }
        let mut s = self.message.clone();
        if !self.keywords.is_empty() {
            s.push_str(self.keyword_lead());
            s.push_str(&self.keywords.join("/"));
            s.push(']');
        }
        if let Some(d) = &self.default {
            s.push_str(&format!(" <{d}>"));
        }
        s.push(':');
        s
    }
    /// What goes between the message and its keywords. A question offers its answers ("Fix any
    /// errors detected? [Yes/No]"), and so does a prompt for an option ([`NO_OR`]): " [". Anything
    /// else offers options besides what it asks for ("Specify next point or [Undo]"): " or [". With
    /// no message, "[". The command line in the window draws the keywords itself and takes this
    /// too.
    pub fn keyword_lead(&self) -> &'static str {
        if self.message.is_empty() {
            "["
        } else if self.message.ends_with('?') || NO_OR.contains(&self.message.as_str()) {
            " ["
        } else {
            " or ["
        }
    }
    /// Match typed text against keywords: full word or the capitalised shortcut, case-insensitive.
    pub fn match_keyword(&self, text: &str) -> Option<String> {
        let t = text.trim();
        if t.is_empty() {
            return None;
        }
        let tl = t.to_ascii_lowercase();
        // A keyword typed with the Greek keyboard layout active (ΘΝΔΟ for Undo) is its Latin keys, unless
        // the prompt offers that spelling itself (a Greek keyword in a LISP program's list): its word
        // or a prefix of it as typed (ΘΝ for ΘΝΔΟ, not UN for Undo) is read before the Latin keys.
        if let Some(latin) = crate::keyboard::latin_keys(t) {
            // Greek letters have case, accents and a final sigma, which the ASCII-only folding above does not see.
            if let Some(typed) = crate::keyboard::greek_fold(t) {
                let greek = || self.keywords.iter().filter_map(|k| crate::keyboard::greek_fold(k).map(|fold| (k, fold)));
                return greek()
                    .find(|(_, k)| *k == typed)
                    .or_else(|| greek().find(|(_, k)| k.starts_with(&typed)))
                    .map(|(k, _)| k.clone())
                    .or_else(|| self.match_latin_keyword(&latin));
            }
            // The Turkish İ or ı: a keyword spelled with it (İptal in a LISP program's list) comes
            // before the Latin i it also types (WİDTH for Width).
            return self.match_latin_keyword(&tl).or_else(|| self.match_latin_keyword(&latin));
        }
        self.match_latin_keyword(&tl)
    }

    /// [`Prompt::match_keyword`] for text in ASCII lower case: as typed, or read as Latin keys.
    fn match_latin_keyword(&self, tl: &str) -> Option<String> {
        let keys = self.keywords.iter().map(|k| {
            let shortcut: String = k.chars().filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit()).collect::<String>().to_ascii_lowercase();
            let shortcut =
                if shortcut.is_empty() { k.chars().next().map(|c| c.to_ascii_lowercase().to_string()).unwrap_or_default() } else { shortcut };
            (k, k.to_ascii_lowercase(), shortcut)
        });
        // A whole keyword or its capital-letter shortcut wins over a prefix of another keyword
        // (`M` is Multiple, not a prefix of mEthod). A prefix reaches past the keyword's last
        // capital, as in AutoCAD: `L` is none of LAyer, LType, ltScale or LWeight (AutoCAD 2024's
        // CHPROP: "Ambiguous response, please clarify..."), `LTS` is ltScale.
        let past_capitals = |k: &str| k.char_indices().rfind(|(_, c)| c.is_ascii_uppercase() || c.is_ascii_digit()).map_or(1, |(i, _)| i + 1);
        keys.clone()
            .find(|(_, kl, sc)| tl == kl.as_str() || tl == sc.as_str())
            .or_else(|| keys.clone().find(|(k, kl, _)| tl.len() >= past_capitals(k) && kl.starts_with(tl)))
            .map(|(k, _, _)| k.clone())
    }
}

/// An input to the active command.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum Input {
    Point(Vec2),
    /// A deferred tangent/perpendicular snap, only sent to prompts that accept it
    /// (`Prompt.deferred`).
    Deferred(crate::snap::Deferred),
    Keyword(String),
    /// Free text or a number/distance/angle to be parsed by the command.
    Text(String),
    /// Objects picked during a selection prompt.
    Pick(Vec<Handle>),
    Enter,
    Cancel,
}

/// What happens after an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Continue,
    Done,
    Cancel,
}

/// A prompt-driven command.
pub trait Interactive: Send {
    /// Command-specific vertex handles: world position and selected state.
    fn vertex_markers(&self, _s: &Session) -> Vec<(Vec2, bool)> {
        Vec::new()
    }
    /// Whether the pending point identifies a vertex directly under the pointer.
    fn picks_raw_vertex(&self) -> bool {
        false
    }

    /// This command has an open undo batch: independent undoable edits must wait until it ends.
    fn exclusive_undo_batch(&self) -> bool {
        false
    }

    /// Whether the command keeps a point, or an object picked by one, for a later input: it then ends
    /// when the space changes ([`crate::Running::points_in`]). A command that asks again after each
    /// step says `false` between them, so that it goes on in the space shown.
    fn holds_point(&self) -> bool {
        true
    }

    /// Whether the command keeps the objects it was given by a selection, made before it started or
    /// at its prompt (a pick, or a keyword such as All), for an input asked for next: a point, a
    /// number or a text. That input is for objects of the space shown then, so the command ends when
    /// the space changes meanwhile, as with a point. It counts only together with
    /// [`Interactive::holds_point`].
    fn holds_object(&self) -> bool {
        false
    }

    /// While this command waited, the group `old` got the name `new`, or none: it was ungrouped, or
    /// the name now belongs to another group.
    fn group_named(&mut self, _old: &str, _new: Option<&str>) {}

    /// While this command waited, the parameter `old` of the drawing `was` got the name `new`.
    fn parameter_named(&mut self, _was: &Drawing, _old: &str, _new: &str) {}

    fn name(&self) -> &'static str;
    fn prompt(&self, s: &Session) -> Prompt;
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step>;
    /// Called just before and just after each [`Interactive::input`] of a running command: what
    /// a command with its own Undo needs to notice that the drawing changed in between.
    fn before_input(&mut self, _s: &Session) {}
    fn after_input(&mut self, _s: &Session) {}
    /// Called once when the command starts (may finish at once, e.g. with a pickfirst selection).
    fn begin(&mut self, _s: &mut Session) -> Result<Step> {
        Ok(Step::Continue)
    }
    /// The clipboard was replaced on purpose for this command ([`Session::adopt_clipboard`]): a paste
    /// takes the new copy as the one it was started for. `true` when it did.
    fn adopt_clipboard(&mut self, _s: &Session) -> bool {
        false
    }
    /// Called when the command is cancelled from outside (Esc, or another command starting),
    /// before it finishes: what it records on every exit path.
    fn cancelled(&mut self, _s: &mut Session) {}
    /// Called when Enter dropped the pending point modifiers (FROM, M2P…) and the command's own
    /// prompt is back. They may have made a point of their own LASTPOINT.
    fn modifiers_dropped(&mut self, _s: &mut Session) {}
    /// Rubber-band geometry for the cursor position.
    fn preview(&self, _s: &Session, _cursor: Vec2) -> Vec<EntityKind> {
        Vec::new()
    }
    /// Preview objects drawn with their own properties (colour, layer, linetype) rather than
    /// the current layer's, as [`Interactive::preview`]'s are: a block reference re-evaluated
    /// under the cursor, drawn as it will look. Drawn under the rubber band.
    fn preview_objects(&self, _s: &Session, _cursor: Vec2) -> Vec<cadcraft_doc::Entity> {
        Vec::new()
    }
    /// The value the cursor would give, as the prompt asks for it (an angle as the drawing
    /// shows angles): what Dynamic Input shows in its box before anything is typed.
    fn live_value(&self, _s: &Session, _cursor: Vec2) -> Option<String> {
        None
    }
    /// The scale factor a pick at the cursor would apply at a prompt asking for one
    /// ([`Prompt::factor`]): what Dynamic Input shows in its box before anything is typed, and the
    /// factor the preview is drawn at wherever there is one. Where a pick would be refused (the
    /// cursor on the base point, a factor too small or not finite) there is none, and the preview
    /// is still drawn, at a fallback factor.
    fn live_factor(&self, _s: &Session, _cursor: Vec2) -> Option<f64> {
        None
    }
    /// What the rollover highlight shows of the object `h` under the cursor, when it is not the
    /// whole object (TRIM: the piece a click there removes; EXTEND: what it adds). `None`: the
    /// whole object, as for any other command.
    fn highlight(&self, _s: &Session, _h: cadcraft_doc::Handle, _cursor: Vec2) -> Option<Vec<EntityKind>> {
        None
    }
    /// What the running command will change wherever the cursor is, highlighted in place of the
    /// object under it (TRIM's Fence and Crossing: every piece the fence or the window will
    /// remove), each with the handle of the object it is part of. `None`: nothing of the kind,
    /// and the object under the cursor is highlighted as [`Interactive::highlight`] says.
    fn highlight_all(&self, _s: &Session, _cursor: Vec2) -> Option<Vec<(cadcraft_doc::Handle, EntityKind)>> {
        None
    }
    /// The preview as existing objects under one transform, when it is that (MOVE, COPY,
    /// ROTATE, SCALE). The UI then draws them from geometry uploaded once instead of rebuilding
    /// the transformed copies every frame; `None` falls back to [`Interactive::preview`].
    fn drag(&self, _s: &Session, _cursor: Vec2) -> Option<Drag> {
        None
    }
    /// The multiline text being typed (MTEXT, once its box is known, with empty contents) or edited
    /// (TEXTEDIT on an MTEXT or a multileader's text, with its contents): where the UI places its
    /// in-place editor and with which height, width, justification and starting text.
    fn editing_mtext(&self) -> Option<cadcraft_doc::MText> {
        None
    }
    /// The text the in-place editor edits: where, how, its current contents and what kind of
    /// object holds it. By default the new multiline text of [`Interactive::editing_mtext`].
    fn text_editor(&self) -> Option<TextEditor> {
        self.editing_mtext().map(|mtext| TextEditor { mtext, kind: EditorKind::NewMText, key: String::new(), extents: None })
    }
    /// What the drawing area shows in place of the drawing while the command runs (DVIEW draws
    /// only its preview set); `None` shows the drawing.
    fn display_only(&self, _s: &Session) -> Option<DisplayOnly> {
        None
    }
    /// The drawing the drawing area shows while the command runs, when that is not the drawing
    /// itself (LAYWALK: a copy with other layers on); `None` shows the drawing. Return the same
    /// `Arc` until what it shows changes, and raise `DocState::revision` when it does: the canvas
    /// rebuilds then.
    fn shown_doc(&self, _s: &Session) -> Option<std::sync::Arc<cadcraft_doc::Drawing>> {
        None
    }
    /// The state of the running LAYWALK, for its window.
    fn layer_walk(&self, _s: &Session) -> Option<crate::LayerWalk> {
        None
    }
    /// Show `chosen` (lower-case layer names; `None`: the drawing as it is) and the `held` layers,
    /// as LAYWALK's window sets them. Other commands ignore it.
    fn set_layer_walk(&mut self, _s: &mut Session, _chosen: Option<std::collections::HashSet<String>>, _held: std::collections::HashSet<String>) {}
    /// A program's edit changed the drawing while the command waits, also while a transparent
    /// command runs over it (LAYWALK drops the layers it had chosen that the drawing no longer has,
    /// so a layer made later under the same name is not taken for them).
    fn doc_edited(&mut self, _s: &mut Session) {}
    /// The attribute values the command waits for, all at once, when the UI should ask for them
    /// in the Edit Attributes dialog (INSERT with ATTDIA 1). Typed answers still work.
    fn attribute_entry(&self) -> Option<AttribEntry> {
        None
    }
    /// The settings dialog the command waits on, by name (QLEADER's Settings: "qleader"): the UI
    /// shows it and answers Enter when it closes. Typed answers still work.
    fn settings_dialog(&self) -> Option<&'static str> {
        None
    }
    /// The images, values in common and values set of the running IMAGEADJUST, for the Adjust
    /// Image window and the canvas, which shows them before they are kept.
    fn image_adjust(&self) -> Option<crate::ImageAdjust> {
        None
    }
    /// Replace what the running IMAGEADJUST has set, as the window's sliders change it.
    fn set_image_adjust(&mut self, _set: crate::ImageSettings) {}
    /// The live parameters of the running array (ARRAYRECT / ARRAYPOLAR), for the array window.
    fn array_live(&self) -> Option<crate::ArrayLive> {
        None
    }
    /// The live array parameters of the running array, read in the current drawing/session.
    /// Default: the old value (create commands keep their own state).
    fn array_live_in(&self, _s: &Session) -> Option<crate::ArrayLive> {
        self.array_live()
    }
    /// Whether the array this command edits still exists (ARRAYEDIT). Default: true.
    fn array_alive(&self, _s: &Session) -> bool {
        true
    }
    /// Replace the running array's live parameters, as the array window's fields change them.
    fn set_array_live(&mut self, _s: &mut Session, _v: &crate::ArrayLive) -> Result<()> {
        Err(crate::EngineError::Other("this command has no live array parameters".into()))
    }
    /// Put the command back at its Main option loop (the state eXit/Enter finishes from).
    /// False when the command cannot commit yet (e.g. the polar centre is still unspecified).
    fn array_set_main(&mut self) -> bool {
        false
    }
    /// Ask the next canvas point to be the polar centre. False when the command has no centre.
    fn array_pick_center(&mut self) -> bool {
        false
    }
    /// The layout viewport handle whose view twist this command edits and records on exit
    /// (DVIEW), if any.
    fn viewport_edit_target(&self) -> Option<cadcraft_doc::Handle> {
        None
    }
}

/// See [`Interactive::display_only`]: the only things drawn in the current view while a command
/// runs. The whole drawing is drawn again when it ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayOnly {
    /// Objects of the drawing, drawn as they are.
    pub handles: Vec<Handle>,
    /// Geometry that is not in the drawing (DVIEW's sample house, or an insert of the drawing's
    /// DVIEWBLOCK block), with its own properties.
    pub extra: Vec<cadcraft_doc::Entity>,
}

/// What the in-place text editor edits ([`Interactive::text_editor`]). The editor answers the
/// command's text prompt with the new contents (`Input::Text`), or Enter to keep the old text.
#[derive(Clone, Debug, PartialEq)]
pub struct TextEditor {
    /// Where the box sits (insertion point, attachment, rotation), its width (0: grows with the
    /// text), text height and style; `contents` is the text to start from.
    pub mtext: cadcraft_doc::MText,
    pub kind: EditorKind,
    /// Which object is being edited: a new key means a new text to load.
    pub key: String,
    /// The drawn text's extents in drawing units, when known (one line of text): the box covers
    /// them, whatever the justification.
    pub extents: Option<cadcraft_geom::Bounds2>,
}

/// The kind of text the in-place editor edits.
#[derive(Clone, Debug, PartialEq)]
pub enum EditorKind {
    /// Multiline text being created (MTEXT).
    NewMText,
    /// Existing multiline text: an MTEXT, a multileader's text.
    MText,
    /// One line of plain text (TEXT, attribute definition): no formatting, Enter finishes.
    Line,
    /// A dimension's text: `<>` stands for the measured value, shown as `measured`.
    Dimension { measured: String },
}

/// See [`Interactive::attribute_entry`]: the block being inserted and the attributes asked for,
/// in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttribEntry {
    pub block: String,
    pub rows: Vec<AttribAsk>,
    /// The drawing the command runs in ([`crate::DocState::uid`]) and its number in
    /// [`Session::commands_started`], stamped by [`Session::attribute_entry`]: a dialog draft
    /// belongs to one command, so a command started afterwards never takes it.
    pub drawing: u64,
    pub command: u64,
}

/// One attribute an INSERT asks for: its tag, prompt and default value; the value of a Verify
/// one is asked again once every value is in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttribAsk {
    pub tag: String,
    pub prompt: String,
    pub default: String,
    pub verify: bool,
}

impl AttribEntry {
    /// An entry as the command builds it, before [`Session::attribute_entry`] stamps the drawing
    /// and command number it belongs to.
    pub(crate) fn idle(block: String, rows: Vec<AttribAsk>) -> Self {
        AttribEntry { block, rows, drawing: 0, command: 0 }
    }

    /// The answers that give the attributes `values` (one per row, in order; a missing one is
    /// the default) when typed in turn: every value, then each Verify attribute's again, as
    /// INSERT asks them once the dialog has shown the values.
    pub fn answers(&self, values: &[String]) -> Vec<String> {
        let value = |i: usize| values.get(i).cloned().unwrap_or_else(|| self.rows.get(i).map(|r| r.default.clone()).unwrap_or_default());
        let mut out: Vec<String> = (0..self.rows.len()).map(value).collect();
        let verify: Vec<String> = self.rows.iter().enumerate().filter(|(_, r)| r.verify).map(|(i, _)| value(i)).collect();
        out.extend(verify);
        out
    }
}

/// See [`Interactive::drag`].
#[derive(Clone, Debug)]
pub struct Drag {
    pub handles: Vec<Handle>,
    pub matrix: Mat3,
    /// Rubber-band geometry drawn as well (the base-to-cursor line), and dragged objects the
    /// matrix can't draw (text MIRROR keeps readable), already transformed.
    pub extra: Vec<EntityKind>,
    /// The dragged objects are the clipboard's ([`Session::clipboard`]), not `handles`.
    pub clipboard: bool,
}

/// Parse a typed point: `x,y[,z]`, `@dx,dy`, `@dist<angle`, `dist<angle`, `#x,y` (absolute),
/// `*x,y` and `*@dx,dy`/`@*dx,dy` (world coordinates).
/// Relative forms use `last`. Polar angles read the default angle settings (degrees from +X,
/// counterclockwise); `parse_point_with` reads a drawing's, `parse_point_in` a UCS too.
pub fn parse_point(text: &str, last: Vec2) -> Option<Vec2> {
    parse_point_with(text, last, &crate::units::AngleSettings::default())
}

/// `parse_point` with polar angles read per `angles` (AUNITS, ANGBASE, ANGDIR); `d<<a` and
/// `d<<<a` measure from +X counterclockwise (in degrees and in AUNITS). A third number is
/// accepted and dropped; [`parse_point3_with`] keeps it.
pub fn parse_point_with(text: &str, last: Vec2, angles: &crate::units::AngleSettings) -> Option<Vec2> {
    parse_point_in(text, last, angles, &crate::ucs::UcsFrame::WORLD)
}

/// [`parse_point_with`] keeping Z: `x,y,z` and `#x,y,z` give that Z, `x,y` and `d<a` lie at
/// z = 0, and the relative forms add to `last`'s Z (`@dx,dy,dz`; `@dx,dy` and `@d<a` keep it,
/// as in AutoCAD).
pub fn parse_point3_with(text: &str, last: Vec3, angles: &crate::units::AngleSettings) -> Option<Vec3> {
    parse_point3_in(text, last, angles, &crate::ucs::UcsFrame::WORLD)
}

/// `parse_point_with` in a UCS: coordinates are UCS coordinates (`x,y` from its origin along its
/// axes, `@dx,dy` along its axes), and polar angles are measured as `angles` says (which carries
/// the UCS rotation, [`crate::units::AngleSettings::ucs`]). A `*` prefix reads the point in
/// world coordinates instead. `last` and the result are world points. A third number is
/// accepted and dropped; [`parse_point3_in`] keeps it.
pub fn parse_point_in(text: &str, last: Vec2, angles: &crate::units::AngleSettings, ucs: &crate::ucs::UcsFrame) -> Option<Vec2> {
    parse_point3_in(text, last.to3(0.0), angles, ucs).map(Vec3::xy)
}

/// [`parse_point_in`] keeping Z, as [`parse_point3_with`] does: `x,y,z` is a UCS point (its Z
/// measured along the UCS Z axis, from its origin), `x,y` and `d<a` lie at world z = 0, and the
/// relative forms add their Z to `last`'s (`@dx,dy` and `@d<a` keep it). `last` and the result
/// are world points.
pub fn parse_point3_in(text: &str, last: Vec3, angles: &crate::units::AngleSettings, ucs: &crate::ucs::UcsFrame) -> Option<Vec3> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let (mut world, t) = match t.strip_prefix('*') {
        Some(r) => (true, r.trim_start()),
        None => (false, t),
    };
    let (rel, body) = if let Some(b) = t.strip_prefix('@') {
        let b = b.trim();
        match b.strip_prefix('*') {
            Some(r) => {
                world = true;
                (true, r.trim_start())
            }
            None => (true, b),
        }
    } else if let Some(b) = t.strip_prefix('#') {
        (false, b.trim())
    } else {
        (false, t)
    };
    if rel && body.is_empty() {
        return Some(last);
    }
    let (frame, angles) = if world { (crate::ucs::UcsFrame::WORLD, angles.world()) } else { (*ucs, *angles) };
    // `p`: a world displacement (polar, whose angle already says the UCS's direction), or UCS
    // coordinates (`x,y`).
    let p = if let Some((d, a)) = body.split_once('<') {
        let dist = crate::units::parse_distance(d)?;
        // `d<<a` / `d<<<a`: the override prefixes keep their `<<` / `<<<`.
        let ang = if a.starts_with('<') { angles.direction(&format!("<{a}"))? } else { angles.direction(a)? };
        let v = Vec2::from_angle(ang) * dist;
        if rel { (last.xy() + v).to3(last.z) } else { (frame.origin.xy() + v).to3(0.0) }
    } else {
        let parts: Vec<&str> = body.split(',').collect();
        if parts.len() < 2 || parts.len() > 3 {
            return None;
        }
        let x = crate::units::parse_distance(parts.first()?)?;
        let y = crate::units::parse_distance(parts.get(1)?)?;
        let z = match parts.get(2) {
            Some(z) => Some(crate::units::parse_distance(z)?),
            None => None,
        };
        let v = Vec2::new(x, y);
        // The UCS Z axis in world coordinates (straight up for the planar UCSs points are read in).
        let dz = frame.z().z;
        if rel {
            (last.xy() + frame.vec_to_wcs(v)).to3(last.z + z.unwrap_or(0.0) * dz)
        } else {
            frame.to_wcs(v).to3(z.map_or(0.0, |z| frame.origin.z + z * dz))
        }
    };
    p.is_finite().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points() {
        let last = Vec2::new(10.0, 10.0);
        assert_eq!(parse_point("3,4", last), Some(Vec2::new(3.0, 4.0)));
        assert_eq!(parse_point("3,4,5", last), Some(Vec2::new(3.0, 4.0)));
        assert_eq!(parse_point("@1,2", last), Some(Vec2::new(11.0, 12.0)));
        assert!(parse_point("@5<90", last).unwrap().near(Vec2::new(10.0, 15.0), 1e-9));
        assert!(parse_point("5<0", last).unwrap().near(Vec2::new(5.0, 0.0), 1e-9));
        assert_eq!(parse_point("#1,1", last), Some(Vec2::new(1.0, 1.0)));
        assert_eq!(parse_point("@", last), Some(last));
        assert_eq!(parse_point("*3,4", last), Some(Vec2::new(3.0, 4.0)));
        assert_eq!(parse_point("*@1,2", last), Some(Vec2::new(11.0, 12.0)));
        assert_eq!(parse_point("@*1,2", last), Some(Vec2::new(11.0, 12.0)));
        assert_eq!(parse_point("*", last), None);
        assert_eq!(parse_point("1", last), None);
        assert_eq!(parse_point("a,b", last), None);
        assert_eq!(parse_point("1,2,3,4", last), None);
    }

    /// A keyword the prompt offers in Greek is matched as spelled (any case, accent or final sigma,
    /// or a prefix) before the Latin reading of the same keys; without one, the keys answer the
    /// Latin keyword.
    #[test]
    fn a_greek_keyword_is_matched_as_spelled_before_its_latin_reading() {
        // ΘΝΔΟ is the keys U-N-D-O, so it answers Undo, unless the prompt offers the Greek word itself
        // (a LISP program's keyword list).
        let both = Prompt::new("", Accept::TEXT).kw(&["Undo", "ΘΝΔΟ"]);
        assert_eq!(both.match_keyword("ΘΝΔΟ").as_deref(), Some("ΘΝΔΟ"));
        assert_eq!(both.match_keyword("θνδο").as_deref(), Some("ΘΝΔΟ"), "Greek case is folded like Latin case");
        assert_eq!(both.match_keyword("Undo").as_deref(), Some("Undo"));
        // A prefix of the Greek word as typed (ΘΝ) is that keyword, not the Latin prefix UN of Undo.
        assert_eq!(both.match_keyword("ΘΝ").as_deref(), Some("ΘΝΔΟ"));
        assert_eq!(both.match_keyword("θν").as_deref(), Some("ΘΝΔΟ"), "in either case");
        assert_eq!(both.match_keyword("θνδό").as_deref(), Some("ΘΝΔΟ"), "with an accent");
        let sigma = Prompt::new("", Accept::TEXT).kw(&["Last", "ΛΑΣΤ"]);
        assert_eq!(sigma.match_keyword("λας").as_deref(), Some("ΛΑΣΤ"), "a final sigma folds too");
        let latin = Prompt::new("", Accept::TEXT).kw(&["Undo"]);
        assert_eq!(latin.match_keyword("ΘΝ").as_deref(), Some("Undo"));
        assert_eq!(latin.match_keyword("ΘΝΔΟ").as_deref(), Some("Undo"));
        assert_eq!(latin.match_keyword("Θ").as_deref(), Some("Undo"), "a Greek-layout shortcut still works");
    }

    /// A keyword a LISP program spells with İ or ı (`(initget "İptal Hayır")`) is answered as typed;
    /// the Latin reading of those letters is for the keywords that have a Latin i.
    #[test]
    fn a_turkish_keyword_is_matched_as_typed_before_its_latin_reading() {
        let own = Prompt::new("", Accept::TEXT).kw(&["İptal", "Hayır", "Width"]);
        for (typed, keyword) in [("İptal", "İptal"), ("İPTAL", "İptal"), ("İ", "İptal"), ("hayır", "Hayır"), ("WİDTH", "Width")] {
            assert_eq!(own.match_keyword(typed).as_deref(), Some(keyword), "{typed}");
        }
        // DİK is the Latin D-I-K in capitals, not the Greek word those keys also type.
        let both = Prompt::new("", Accept::TEXT).kw(&["Dik", "ΔΙΚ"]);
        assert_eq!(both.match_keyword("DİK").as_deref(), Some("Dik"));
        assert_eq!(both.match_keyword("ΔΙΚ").as_deref(), Some("ΔΙΚ"));
    }

    #[test]
    fn points_with_z() {
        let last = Vec3::new(10.0, 10.0, 1.0);
        let p3 = |t: &str| parse_point3_with(t, last, &crate::units::AngleSettings::default());
        assert_eq!(p3("1,2"), Some(Vec3::new(1.0, 2.0, 0.0)));
        assert_eq!(p3("1,2,3"), Some(Vec3::new(1.0, 2.0, 3.0)));
        assert_eq!(p3("#10,20,30"), Some(Vec3::new(10.0, 20.0, 30.0)));
        assert_eq!(p3("*1,2,3"), Some(Vec3::new(1.0, 2.0, 3.0)));
        // Relative input adds to the last point's Z; without a third number Z stays.
        assert_eq!(p3("@0,0,5"), Some(Vec3::new(10.0, 10.0, 6.0)));
        assert_eq!(p3("@1,2"), Some(Vec3::new(11.0, 12.0, 1.0)));
        assert_eq!(p3("@"), Some(last));
        assert!(p3("@5<90").is_some_and(|p| (p - Vec3::new(10.0, 15.0, 1.0)).len() < 1e-9));
        assert!(p3("5<0").is_some_and(|p| (p - Vec3::new(5.0, 0.0, 0.0)).len() < 1e-9));
        // Hostile forms: rejected, no panic.
        for t in ["1,2,3,4", "1,2,", "1,2,z", "1,2,inf", "1,2,NaN", ",,", "@,,1"] {
            assert_eq!(p3(t), None, "{t}");
        }
        let far = Vec3::new(0.0, 0.0, f64::MAX);
        assert_eq!(parse_point3_with("@0,0,1e308", far, &crate::units::AngleSettings::default()), None);
        // The 2D form is unchanged.
        assert_eq!(parse_point("3,4,5", Vec2::new(10.0, 10.0)), Some(Vec2::new(3.0, 4.0)));
        // In a UCS: a typed Z is measured from its origin; `x,y` lies at z = 0; `@` adds to `last`.
        let ucs = crate::ucs::UcsFrame::new(Vec3::new(5.0, 0.0, 2.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)).unwrap();
        let angles = crate::units::AngleSettings::default();
        let u3 = |t: &str| parse_point3_in(t, Vec3::new(0.0, 0.0, 4.0), &angles, &ucs);
        assert!(u3("1,0,3").is_some_and(|p| (p - Vec3::new(5.0, 1.0, 5.0)).len() < 1e-9));
        assert!(u3("1,0").is_some_and(|p| (p - Vec3::new(5.0, 1.0, 0.0)).len() < 1e-9));
        assert!(u3("@1,0,1").is_some_and(|p| (p - Vec3::new(0.0, 1.0, 5.0)).len() < 1e-9));
        assert!(u3("*1,0,3").is_some_and(|p| (p - Vec3::new(1.0, 0.0, 3.0)).len() < 1e-9));
    }

    #[test]
    fn keywords() {
        let p = Prompt::new("Specify next point", Accept::POINT).kw(&["Undo", "Close"]);
        assert_eq!(p.display(), "Specify next point or [Undo/Close]:");
        let q = Prompt::new("Erase polyline?", Accept::TEXT).kw(&["Yes", "No"]).default("No");
        assert_eq!(q.display(), "Erase polyline? [Yes/No] <No>:");
        // A prompt for an option has no "or", as AutoCAD writes it.
        let o = Prompt::new("Enter an option", Accept::TEXT).kw(&["Close", "Join"]);
        assert_eq!(o.display(), "Enter an option [Close/Join]:");
        let c = Prompt::new("New color", Accept::TEXT).kw(&["Truecolor", "COlorbook"]).default("BYLAYER");
        assert_eq!(c.display(), "New color [Truecolor/COlorbook] <BYLAYER>:");
        let b = Prompt::new("Enter block name", Accept::TEXT).kw(&["?"]);
        assert_eq!(b.display(), "Enter block name or [?]:");
        assert_eq!(p.match_keyword("u").as_deref(), Some("Undo"));
        assert_eq!(p.match_keyword("CL").as_deref(), Some("Close"));
        assert_eq!(p.match_keyword("x"), None);
        let q = Prompt::new("", Accept::POINT).kw(&["3P", "2P", "Ttr"]);
        assert_eq!(q.match_keyword("3p").as_deref(), Some("3P"));
        assert_eq!(q.match_keyword("t").as_deref(), Some("Ttr"));
        // A prefix reaches past the last capital (AutoCAD 2024's CHPROP: `L` is ambiguous).
        let c =
            Prompt::new("Enter property to change", Accept::TEXT).kw(&["Color", "LAyer", "LType", "ltScale", "LWeight", "Thickness", "TRansparency"]);
        assert_eq!(c.match_keyword("l"), None);
        assert_eq!(c.match_keyword("la").as_deref(), Some("LAyer"));
        assert_eq!(c.match_keyword("lts").as_deref(), Some("ltScale"));
        assert_eq!(c.match_keyword("s").as_deref(), Some("ltScale"));
        assert_eq!(c.match_keyword("tr").as_deref(), Some("TRansparency"));
        // Even when no other keyword starts with it: AutoCAD 2024 answers QDIM's `DA` with "Point or
        // option keyword required." and PEDIT's vertex `E` with "Invalid option keyword.".
        let q = Prompt::new("", Accept::POINT).kw(&[
            "Continuous",
            "Staggered",
            "Baseline",
            "Ordinate",
            "Radius",
            "Diameter",
            "datumPoint",
            "Edit",
            "seTtings",
        ]);
        assert_eq!(q.match_keyword("da"), None);
        assert_eq!(q.match_keyword("datump").as_deref(), Some("datumPoint"));
        assert_eq!(q.match_keyword("p").as_deref(), Some("datumPoint"));
        let v = Prompt::new("", Accept::TEXT).kw(&["Next", "Previous", "Break", "Insert", "Move", "Regen", "Straighten", "Tangent", "Width", "eXit"]);
        assert_eq!(v.match_keyword("e"), None);
        assert_eq!(v.match_keyword("ex").as_deref(), Some("eXit"));
    }

    /// The world-relative prefixes, in either order, measure the polar angle in the WCS as
    /// `parse_point_in` does; plain relative polar input is measured in the UCS.
    #[test]
    fn polar_text_reads_world_relative_prefixes() {
        let half_pi = std::f64::consts::FRAC_PI_2;
        let angles = crate::units::AngleSettings { ucs: half_pi, ..Default::default() };
        let (d, a) = parse_polar_text("@10<0", &angles).unwrap();
        assert!((d - 10.0).abs() < 1e-12 && (a - half_pi).abs() < 1e-12, "{d} {a}");
        for t in ["@*10<0", "*@10<0", " * @ 10<0", "@ *10<0"] {
            let (d, a) = parse_polar_text(t, &angles).unwrap_or_else(|| panic!("{t}"));
            assert!((d - 10.0).abs() < 1e-12 && a.abs() < 1e-12, "{t}: {d} {a}");
            let p = parse_point_in(t, Vec2::ZERO, &angles, &crate::ucs::UcsFrame::WORLD).unwrap();
            assert!(p.near(Vec2::from_angle(a) * d, 1e-9), "{t}: {p:?}");
        }
        // A distance is read as the typed point reads it: a fraction counts.
        for t in ["@1/2<0", "@*1/2<0", "*@1/2<0"] {
            let (d, _) = parse_polar_text(t, &angles).unwrap_or_else(|| panic!("{t}"));
            assert!((d - 0.5).abs() < 1e-12, "{t}: {d}");
        }
        assert_eq!(parse_polar_text("*10<0", &angles), None);
        assert_eq!(parse_polar_text("**@10<0", &angles), None);
    }
}
