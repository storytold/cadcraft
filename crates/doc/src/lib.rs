//! The CADCraft drawing database.
//!
//! A [`Drawing`] holds the header variables, symbol tables (layers, linetypes, styles), block
//! definitions, model space and paper-space layouts. Entity collections are copy-on-write
//! ([`EntityStore`]), so a whole-drawing clone is cheap and serves as an undo snapshot.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod array;
mod constraint;
mod entity;
mod extents;
mod format;
mod gdt;
mod header;
pub mod library;
mod names;
mod ole;
mod plotstyle;
mod plotter;
mod raster;
mod refedit;
mod store;
mod storey;
mod tables;
mod xclip;

use std::collections::{BTreeMap, BTreeSet};

pub use array::*;
pub use cadcraft_color as color;
pub use cadcraft_geom as geom;
pub use constraint::*;
pub use entity::*;
pub use extents::{
    BlockBoundsCache, MAX_BLOCK_DEPTH, STROKE_ADV_MAX, STROKE_ADV_MIN, ViewportBounds, entity_bounds, entity_bounds_cached, extent_bounds,
    extent_bounds_cached, has_ole_picture, ole_data, ole_frame, ole_frame_accepts, ole_frame_transform, ole_key, point_on_defpoints,
};
pub use format::Format;
pub use gdt::*;
pub use header::{HVal, Header};
pub use names::{Named, NamedList, NamedMap};
pub use ole::{
    bitmap_file as ole_bitmap_file, compound_file as ole_compound_file, dib_fits, dib_of_rgba, emf_bytes as ole_emf_bytes,
    frame_data as ole_frame_data, is_metafile as ole_is_metafile,
};
pub use plotstyle::*;
pub use plotter::*;
pub use raster::{OleKey, Raster, Rasters, RastersRef};
pub use refedit::{RefEdit, WorkItem, XrefSource};
pub use store::EntityStore;
pub use storey::*;
pub use tables::*;
pub use xclip::{ClipBoundary, MAX_CLIP_VERTICES};

/// Handles at or above this are not followed: a file may name one (an object's handle, or its
/// `$HANDSEED`), and the four billion handles above the limit stay free for the drawing's own
/// growth. A file's handles keep their identity, however high they are (#913, #939).
pub const HANDLE_LIMIT: u64 = u64::MAX - 0xFFFF_FFFF;

/// The furthest handle seed a drawing and its copies have reached ([`Drawing::handle_floor`]),
/// counted in passes through the handle range: off the top the seed goes on at the bottom of the
/// reserved band in the next pass. A copy left in an earlier pass (an undo step from before the
/// wrap) starts where the latest pass stands, not at its own seed near the top, which a later copy
/// already gave out.
/// Cloning shares the furthest point and copies the drawing's own pass: the copies an undo keeps
/// are the same drawing at other times.
#[derive(Clone, Debug, Default)]
pub struct HandleFloor {
    /// The furthest (pass, seed) reached by any copy.
    reached: std::sync::Arc<std::sync::Mutex<(u64, u64)>>,
    /// The pass this drawing's `handseed` is in.
    pass: u64,
}

impl HandleFloor {
    fn reached(&self) -> (u64, u64) {
        *self.reached.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    /// The pass a new handle is taken in and the seed it starts from: this drawing's own seed,
    /// or the furthest one reached in that pass if higher; the latest pass's seed if a copy went
    /// on past the top meanwhile.
    fn start(&self, seed: u64) -> (u64, u64) {
        let (pass, reached) = self.reached();
        match pass.cmp(&self.pass) {
            std::cmp::Ordering::Greater => (pass, reached),
            std::cmp::Ordering::Equal => (pass, seed.max(reached)),
            std::cmp::Ordering::Less => (self.pass, seed),
        }
    }
    fn raise(&self, pass: u64, seed: u64) {
        let mut reached = self.reached.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *reached = (*reached).max((pass, seed));
    }
}

/// Always equal: the floor is the session's history of a drawing, not its content, so two
/// drawings with the same objects and seed compare equal whatever was undone in either.
impl PartialEq for HandleFloor {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// File data CADCraft doesn't model, kept for saving (#528).
pub mod dynblock;
pub mod foreign;
/// The cancel flag and progress a host shares with a file read on another thread (#3830).
pub mod read_control;

#[derive(Debug, thiserror::Error)]
pub enum DocError {
    #[error("no such layer `{0}`")]
    NoLayer(String),
    #[error("no such block `{0}`")]
    NoBlock(String),
    #[error("no such entity {0:?}")]
    NoEntity(Handle),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, DocError>;

/// Which entity collection: model space or a named layout's paper space.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Space {
    #[default]
    Model,
    Paper(String),
}

impl Space {
    /// Whether this is a layout's paper space.
    pub fn is_paper(&self) -> bool {
        matches!(self, Space::Paper(_))
    }

    /// The layout whose paper space this is; `None` for model space.
    pub fn layout(&self) -> Option<&str> {
        match self {
            Space::Paper(n) => Some(n),
            Space::Model => None,
        }
    }

    /// The tab name (CTAB): `Model`, or the layout's name.
    pub fn tab_name(&self) -> &str {
        self.layout().unwrap_or("Model")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub header: Header,
    /// File data CADCraft does not model, written back on save.
    pub foreign: std::sync::Arc<foreign::Foreign>,
    /// Layers in table order; [`Drawing::layer`] looks them up by name.
    pub layers: NamedList<Layer>,
    /// Linetypes in table order; [`Drawing::linetype`] looks them up by name.
    pub linetypes: NamedList<Linetype>,
    /// Text styles in table order; [`Drawing::text_style`] looks them up by name.
    pub text_styles: NamedList<TextStyle>,
    /// Dimension styles in table order; [`Drawing::dim_style`] looks them up by name.
    pub dim_styles: NamedList<DimStyle>,
    pub mleader_styles: Vec<MLeaderStyle>,
    /// Table styles in table order; looked up by name with [`NamedList::by_name`].
    pub table_styles: NamedList<TableStyle>,
    /// Multiline styles (MLSTYLE); STANDARD is always there.
    pub mline_styles: Vec<MLineStyle>,
    /// Block definitions by name; [`Drawing::block`] looks them up.
    pub blocks: NamedMap<std::sync::Arc<Block>>,
    pub model: EntityStore,
    /// Model layout's page setup, or the default extents-to-fit setup for a new drawing.
    pub model_page: Option<PageSetup>,
    /// The Model layout's own flags as the file had them (see [`Layout::flags`]); `None` for a
    /// new drawing.
    pub model_layout_flags: Option<i64>,
    /// Layouts in list order (`tab_order` orders the tabs); [`Drawing::layout`] looks them up by name.
    pub layouts: NamedList<Layout>,
    /// The layout a file marks active (its block is `*Paper_Space`, the others `*Paper_SpaceN`),
    /// written active again. `None`, or a layout that no longer exists: the first by tab order.
    pub active_layout: Option<String>,
    pub views: Vec<NamedView>,
    /// Model space viewport configurations (VPORTS): the tiles shown and named ones.
    pub vports: Vec<VportConfig>,
    pub ucss: Vec<Ucs>,
    pub layer_states: Vec<LayerState>,
    /// The building's storeys and the current one (see [`Storeys`]); empty when unused.
    pub storeys: Storeys,
    /// The storey shown as a ghost beneath the current one, for this session only. Never written
    /// to a file.
    pub ghost_storey: Option<u32>,
    /// The colour the ghost storey is drawn in, for this session only.
    pub ghost_color: cadcraft_color::Rgb,
    /// The ghost colour was chosen for this drawing (STOREY.GHOST) and is not the user's setting
    /// (session only).
    pub ghost_color_chosen: bool,
    /// Hatches of the ghost storey are drawn (and snapped to); off, only the current storey's
    /// hatches show (session only, from the user's settings).
    pub ghost_hatches: bool,
    /// Each storey keeps the blueprint it was last shown with (session only, from the user's
    /// settings): going back to a storey brings its blueprint back.
    pub ghost_per_storey: bool,
    /// The blueprint each storey was left with: (storey, its blueprint or none), session only.
    pub ghost_memory: Vec<(u32, Option<u32>)>,
    /// The ghost storey before it was turned off, for turning it on again (session only).
    pub ghost_last: Option<u32>,
    pub groups: Vec<Group>,
    /// Plot style tables kept with the drawing (STYLESMANAGER); they shadow built-in tables of
    /// the same name.
    pub plot_style_tables: Vec<PlotStyleTable>,
    /// Named page setups (the PLOTSETTINGS objects of the `ACAD_PLOTSETTINGS` dictionary), in
    /// file order: plot settings saved under a name that a layout or a plot can take.
    pub page_setups: Vec<NamedPageSetup>,
    /// The file's `ACAD_PLOTSETTINGS` dictionary and the PLOTSETTINGS objects in it that
    /// [`Drawing::page_setups`] were read from; `None` when none were read. Saving rewrites or
    /// leaves out only these: any other object of the dictionary stays as read.
    pub file_page_setups: Option<FilePageSetups>,
    /// Parametric constraints (GEOMCONSTRAINT / DIMCONSTRAINT).
    pub constraints: Vec<Constraint>,
    /// User parameters and parametric settings.
    pub parametric: Parametric,
    /// The annotation scale list (SCALELISTEDIT).
    pub scales: Vec<AnnoScale>,
    /// Next free handle.
    pub handseed: u64,
    /// The furthest seed this drawing and its copies (the undo steps) have reached: an undo
    /// brings an older `handseed` back, and new handles still start above every handle given
    /// out meanwhile, so an old name of an undone object never reaches a new one (#4010).
    pub handle_floor: HandleFloor,
    /// The handles below `handseed` this drawing passed over to start where `handle_floor`
    /// stands: a copy of it that was later undone gave them out, this drawing did not
    /// ([`Drawing::gave_out`]).
    pub passed_over: Vec<std::ops::Range<u64>>,
    /// Handles a file's records hold in the reserved band, recorded while reading before the
    /// record is placed: [`Drawing::new_handle`] skips them meanwhile. [`Drawing::bump_handseed`]
    /// does not follow them (#913). Emptied once the file is read; never written to a file.
    pub reserved_handles: BTreeSet<u64>,
    /// Objects hidden for this session by ISOLATEOBJECTS / HIDEOBJECTS. Never written to a file:
    /// a drawing opens with everything shown again.
    pub hidden_objects: BTreeSet<Handle>,
    /// Model space's earlier UCSs for UCS Previous, oldest first (each layout keeps its own,
    /// [`Layout::ucs_previous`]). Part of the drawing so undo restores them with the UCS. Never
    /// written to a file.
    pub ucs_previous: Vec<Ucs>,
    /// What reading the file left out (a DWG's object records the reader couldn't decode), told
    /// to the user when the drawing opens. Never written to a file.
    pub read_notes: Vec<String>,
    /// The in-place block reference edit in progress (REFEDIT). Never written to a file; files are
    /// written from [`Drawing::committed`].
    pub refedit: Option<RefEdit>,
    /// Records of the file this drawing was read from that the reader could not place (a damaged
    /// file), counted by the section they came from. Never written to a file.
    pub skipped_records: BTreeMap<String, usize>,
    /// A save option, set on the copy SAVEAS `portableFonts` writes: the file gets Windows fonts
    /// for the Linux fonts of text styles, and each style keeps its own in CADCraft xdata, so the
    /// drawing reopens with it. Never set on an open drawing.
    pub portable_fonts: bool,
    /// The pixels of the raster images that are loaded (IMAGE). Never written to a file.
    pub rasters: Rasters,
    /// The LAYER table of the file this drawing was read from, in the file's order and under
    /// the layers' current names: proxy graphics name layers by their index in it, and saving
    /// turns those indices into the written table's (#3094). An empty name stands for a record
    /// without one. Empty for a drawing not read from a file.
    pub proxy_layers: Vec<String>,
    /// The LTYPE table of that file in the same way, without ByBlock and ByLayer (proxy graphics
    /// count the others).
    pub proxy_linetypes: Vec<String>,
}

impl Default for Drawing {
    fn default() -> Self {
        Drawing::new_imperial()
    }
}

impl Drawing {
    /// An empty drawing with the standard tables (inch-based, like acad.dwt-style defaults).
    pub fn new_imperial() -> Self {
        let mut d = Drawing::bare();
        d.header = Header::imperial();
        d
    }
    /// An empty metric drawing (millimetres, ISO-25 dimensions, multileaders and tables to match).
    pub fn new_metric() -> Self {
        let mut d = Drawing::bare();
        d.header = Header::metric();
        d.scales = metric_scales();
        d.dim_styles.push(DimStyle::iso25());
        d.mleader_styles = vec![MLeaderStyle::metric()];
        d.table_styles = vec![TableStyle::metric()].into();
        d.header.set_str("DIMSTYLE", "ISO-25");
        d
    }
    fn bare() -> Self {
        Drawing {
            header: Header::default(),
            foreign: std::sync::Arc::default(),
            layers: vec![Layer::default(), Layer { name: "Defpoints".into(), plot: false, ..Layer::default() }].into(),
            linetypes: vec![
                Linetype { name: "ByBlock".into(), description: String::new(), pattern: Vec::new() },
                Linetype { name: "ByLayer".into(), description: String::new(), pattern: Vec::new() },
                Linetype::continuous(),
            ]
            .into(),
            text_styles: vec![TextStyle::default()].into(),
            dim_styles: vec![DimStyle::default()].into(),
            mleader_styles: vec![MLeaderStyle::default()],
            table_styles: vec![TableStyle::default()].into(),
            mline_styles: vec![MLineStyle::default()],
            blocks: NamedMap::default(),
            model: EntityStore::new(),
            model_page: None,
            model_layout_flags: None,
            layouts: vec![Layout::new("Layout1", 1), Layout::new("Layout2", 2)].into(),
            active_layout: None,
            views: Vec::new(),
            vports: Vec::new(),
            ucss: Vec::new(),
            layer_states: Vec::new(),
            storeys: Storeys::default(),
            ghost_storey: None,
            ghost_color: DEFAULT_GHOST_COLOR,
            ghost_color_chosen: false,
            ghost_hatches: true,
            ghost_per_storey: true,
            ghost_memory: Vec::new(),
            ghost_last: None,
            groups: Vec::new(),
            plot_style_tables: Vec::new(),
            page_setups: Vec::new(),
            file_page_setups: None,
            constraints: Vec::new(),
            parametric: Parametric::default(),
            scales: imperial_scales(),
            handseed: 0x100,
            handle_floor: HandleFloor::default(),
            passed_over: Vec::new(),
            reserved_handles: BTreeSet::new(),
            hidden_objects: BTreeSet::new(),
            ucs_previous: Vec::new(),
            read_notes: Vec::new(),
            refedit: None,
            skipped_records: BTreeMap::new(),
            portable_fonts: false,
            rasters: Rasters::default(),
            proxy_layers: Vec::new(),
            proxy_linetypes: Vec::new(),
        }
    }

    /// Allocate a fresh handle: [`Drawing::next_handle`], with the seed moved past it. Past the
    /// top of the range the drawing goes on growing in the reserved band (#913).
    pub fn new_handle(&mut self) -> Handle {
        let (pass, start) = self.handle_floor.start(self.handseed);
        if pass > self.handle_floor.pass {
            // A later copy went on past the top of the range: this one goes on in that pass, from
            // where it stands, and gave out none of the band below it.
            self.handle_floor.pass = pass;
            if start > HANDLE_LIMIT {
                self.passed_over.push(HANDLE_LIMIT..start);
            }
        } else if start > self.handseed {
            self.passed_over.push(self.handseed..start);
        }
        self.handseed = start;
        let h = self.next_handle();
        self.handseed = h.0.checked_add(1).unwrap_or(HANDLE_LIMIT);
        if h.0 < start || h.0 == u64::MAX {
            // The search went past the top of the range: the seed is in the next pass.
            self.handle_floor.pass += 1;
        }
        self.handle_floor.raise(self.handle_floor.pass, self.handseed);
        h
    }
    /// Whether this drawing gave `h` out: it is below the seed and not one the drawing passed over
    /// because an undone copy of it had given it out.
    pub fn gave_out(&self, h: Handle) -> bool {
        h.0 < self.handseed && !self.passed_over.iter().any(|r| r.contains(&h.0))
    }
    /// Give this drawing a floor of its own, at the value it has now: for a copy that becomes a
    /// separate drawing (another document, a file written from it), so new handles in one do not
    /// move the other's.
    pub fn detach_floor(&mut self) {
        let reached = self.handle_floor.reached();
        self.handle_floor = HandleFloor { reached: std::sync::Arc::new(std::sync::Mutex::new(reached)), pass: self.handle_floor.pass };
    }
    /// The handle [`Drawing::new_handle`] gives out next (AutoCAD's `HANDSEED`), without taking it:
    /// the first one nothing holds, at or above the seed and the floor ([`Drawing::handle_floor`]);
    /// for a copy still in a pass before a wrap, at or above the latest pass's seed instead. It skips
    /// - the handles the drawing's file gave the objects CADCraft writes itself
    ///   ([`foreign::Foreign::handles`]): AutoLISP names those objects by them, and a file
    ///   CADCraft wrote numbers them above its `$HANDSEED` (#495);
    /// - handles an object or a file record being read holds in the reserved band above
    ///   [`HANDLE_LIMIT`]. A hostile or damaged file may name a `$HANDSEED` there, and a file
    ///   object may hold that same handle; the seed does not follow a file's handles in the band,
    ///   so taking it as-is would hand the file's object's handle to a new object and
    ///   `EntityStore` would replace it (#913, #1921);
    /// - handle 0, which a file reads as "no handle".
    ///
    /// Off the top of the range it goes on at the bottom of the band.
    ///
    /// Cost: below the band the reader and [`Drawing::bump_handseed`] keep the seed above every
    /// handle an object holds (AUDIT repairs a drawing where that fails), and reserved handles are
    /// all in the band, so there only `foreign.handles` is looked up. The scan of every space and
    /// block definition runs only for a candidate in the band. Every handle skipped is a distinct
    /// one something holds, so the walk ends within one step more than the count of held handles.
    pub fn next_handle(&self) -> Handle {
        let held = |h: u64| {
            h == 0
                || self.foreign.handles.contains_key(&Handle(h))
                || (h >= HANDLE_LIMIT && (self.reserved_handles.contains(&h) || self.handle_in_use(Handle(h))))
        };
        let mut h = self.handle_floor.start(self.handseed).1;
        // Counted only once a handle is skipped, so the usual first-try answer costs nothing.
        let mut steps_left: Option<usize> = None;
        while held(h) {
            let left = steps_left.get_or_insert_with(|| self.held_handle_count());
            let Some(rest) = left.checked_sub(1) else { break };
            *left = rest;
            h = h.checked_add(1).unwrap_or(HANDLE_LIMIT);
        }
        Handle(h)
    }

    /// Whether an object in any space or block definition already holds `h`.
    fn handle_in_use(&self, h: Handle) -> bool {
        self.model.contains(h) || self.layouts.iter().any(|l| l.entities.contains(h)) || self.blocks.values().any(|b| b.entities.contains(h))
    }
    /// An upper bound on how many handles [`Drawing::next_handle`] can find held, plus handle 0.
    fn held_handle_count(&self) -> usize {
        let spaces = self.layouts.iter().map(|l| l.entities.len()).chain(self.blocks.values().map(|b| b.entities.len()));
        spaces
            .fold(self.model.len(), usize::saturating_add)
            .saturating_add(self.foreign.handles.len())
            .saturating_add(self.reserved_handles.len())
            .saturating_add(1)
    }
    /// Record a handle a file's record holds in the reserved band, before the record is placed in
    /// the drawing, so [`Drawing::new_handle`] does not hand it to an object read earlier (#1276).
    ///
    /// Only handles at or above [`HANDLE_LIMIT`] are recorded: below it [`Drawing::bump_handseed`]
    /// already moves the seed past them. The reservation stays separate from the seed because the
    /// writer's growth lives above the limit and a file's handles there are not followed (#913).
    pub fn reserve_handle(&mut self, h: Handle) {
        if h.0 >= HANDLE_LIMIT {
            self.reserved_handles.insert(h.0);
        }
    }

    /// Make sure future handles don't collide with `h` (after loading a file).
    ///
    /// A handle at or above [`HANDLE_LIMIT`] is the file's own and stays as it is: it is not
    /// followed, so a new object is never given the top handle and the file's object is never
    /// replaced (#913). The handles above the limit are the drawing's room to grow.
    pub fn bump_handseed(&mut self, h: Handle) {
        if h.0 >= self.handseed && h.0 < HANDLE_LIMIT {
            self.handseed = h.0 + 1;
            self.handle_floor.raise(self.handle_floor.pass, self.handseed);
        }
    }

    /// The first layer named `name`, without case.
    pub fn layer(&self, name: &str) -> Option<&Layer> {
        self.layers.by_name(name)
    }
    /// The first layer named `name`, without case, to change.
    pub fn layer_mut(&mut self, name: &str) -> Option<&mut Layer> {
        self.layers.by_name_mut(name)
    }
    /// The first linetype named `name`, without case.
    pub fn linetype(&self, name: &str) -> Option<&Linetype> {
        self.linetypes.by_name(name)
    }
    /// The first text style named `name`, without case.
    pub fn text_style(&self, name: &str) -> Option<&TextStyle> {
        self.text_styles.by_name(name)
    }
    /// The height a TEXT, ATTRIB or ATTDEF is drawn and measured at: its own, unless its file
    /// stored none (0, which the DXF reader keeps as 1e-9); then the height a new text gets, its
    /// style's fixed height, else TEXTSIZE (2.5 when neither is positive). The stored value is
    /// left as read, so saving writes it back unchanged.
    pub fn text_height(&self, t: &Text) -> f64 {
        self.usable_text_height(t.height, &t.style)
    }
    /// The height an MTEXT is laid out and measured at, by the rule of [`Self::text_height`].
    pub fn mtext_height(&self, t: &MText) -> f64 {
        self.usable_text_height(t.height, &t.style)
    }
    fn usable_text_height(&self, own: f64, style: &str) -> f64 {
        let usable = |h: f64| h.is_finite() && h > 1e-9;
        if usable(own) {
            return own;
        }
        let fixed = self.text_style(style).map_or(0.0, |s| s.height);
        if usable(fixed) {
            return fixed;
        }
        let size = self.header.f64("TEXTSIZE", 2.5);
        if usable(size) { size } else { 2.5 }
    }
    /// The first dimension style named `name`, without case.
    pub fn dim_style(&self, name: &str) -> Option<&DimStyle> {
        self.dim_styles.by_name(name)
    }

    /// The DIM* variables in the header that differ from the current dimension style, as
    /// [`DimStyle`] fields: AutoCAD's style overrides (set with SETVAR), which new dimensions
    /// take on.
    pub fn dim_overrides(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut out = serde_json::Map::new();
        let Some(st) = self.dim_style(&self.header.str("DIMSTYLE", "Standard")) else { return out };
        let base = serde_json::to_value(st).unwrap_or_default();
        for (var, field) in DIMVARS {
            let Some(v) = self.header.get(var).and_then(|h| serde_json::to_value(h).ok()) else { continue };
            let mut cand = st.clone();
            if !cand.apply_fields(&serde_json::Map::from_iter([((*field).to_string(), v)])).is_empty() {
                continue;
            }
            let Some(cv) = serde_json::to_value(&cand).ok().and_then(|c| c.get(*field).cloned()) else { continue };
            let same = match (base.get(*field), &cv) {
                // An empty dimension linetype names ByBlock. DWG can spell that builtin explicitly.
                (Some(serde_json::Value::String(a)), serde_json::Value::String(b))
                    if matches!(*field, "dimLinetype" | "extLinetype1" | "extLinetype2") =>
                {
                    let a = if a.is_empty() { "ByBlock" } else { a };
                    let b = if b.is_empty() { "ByBlock" } else { b };
                    a.eq_ignore_ascii_case(b)
                }
                (Some(serde_json::Value::String(a)), serde_json::Value::String(b))
                    if matches!(*field, "textStyle" | "arrowBlock" | "arrowBlock1" | "arrowBlock2" | "leaderArrowBlock") =>
                {
                    a.eq_ignore_ascii_case(b)
                }
                (b, cv) => b == Some(cv),
            };
            if !same {
                out.insert((*field).to_string(), cv);
            }
        }
        out
    }

    /// Set the header's DIM* variables to the current dimension style's values, clearing the
    /// overrides (as making a style current or editing it does). Variables the header doesn't
    /// carry stay absent; ones that can't hold the style's value are removed.
    pub fn sync_dim_vars(&mut self) {
        let Some(st) = self.dim_style(&self.header.str("DIMSTYLE", "Standard")) else { return };
        let v = serde_json::to_value(st).unwrap_or_default();
        for (var, field) in DIMVARS {
            let Some(old) = self.header.get(var) else { continue };
            let new = match (old, v.get(*field)) {
                (HVal::Int(_), Some(serde_json::Value::Bool(b))) => Some(HVal::Int(i64::from(*b))),
                (HVal::Int(_), Some(serde_json::Value::Number(n))) => {
                    n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 1e15).map(|f| f as i64)).map(HVal::Int)
                }
                (HVal::Real(_), Some(serde_json::Value::Number(n))) => n.as_f64().map(HVal::Real),
                (HVal::Str(_), Some(serde_json::Value::String(s))) => Some(HVal::Str(s.clone())),
                _ => None,
            };
            match new {
                Some(h) => self.header.set(var, h),
                None => {
                    self.header.vars.remove(*var);
                }
            }
        }
    }
    /// The block named exactly `name`, else the first by name order named `name` without case.
    pub fn block(&self, name: &str) -> Option<&std::sync::Arc<Block>> {
        self.blocks.by_name(name)
    }
    /// The first layout named `name`, without case.
    pub fn layout(&self, name: &str) -> Option<&Layout> {
        self.layouts.by_name(name)
    }

    /// Add a layer if missing; returns whether it was created.
    pub fn ensure_layer(&mut self, name: &str) -> bool {
        if self.layer(name).is_some() {
            return false;
        }
        self.layers.push(Layer::new(name));
        true
    }

    /// The layouts in the order their paper space blocks are named in a file: the active one
    /// (`*Paper_Space`) first, then the others by tab order (`*Paper_Space0`, `*Paper_Space1`, …).
    pub fn paper_space_layouts(&self) -> Vec<&Layout> {
        let mut ls: Vec<&Layout> = self.layouts.iter().collect();
        ls.sort_by_key(|l| l.tab_order);
        if let Some(i) = self.active_layout.as_ref().and_then(|a| ls.iter().position(|l| l.name.eq_ignore_ascii_case(a))) {
            let active = ls.remove(i);
            ls.insert(0, active);
        }
        ls
    }

    pub fn space(&self, space: &Space) -> Option<&EntityStore> {
        match space {
            Space::Model => Some(&self.model),
            Space::Paper(n) => self.layouts.iter().find(|l| &l.name == n).map(|l| &l.entities),
        }
    }
    pub fn space_mut(&mut self, space: &Space) -> Option<&mut EntityStore> {
        match space {
            Space::Model => Some(&mut self.model),
            Space::Paper(n) => self.layouts.iter_mut().find(|l| &l.name == n).map(|l| &mut l.entities),
        }
    }

    /// Find an entity in model space or any layout.
    pub fn entity(&self, h: Handle) -> Option<&std::sync::Arc<Entity>> {
        self.model.get(h).or_else(|| self.layouts.iter().find_map(|l| l.entities.get(h)))
    }
    pub fn space_of(&self, h: Handle) -> Option<Space> {
        if self.model.contains(h) {
            return Some(Space::Model);
        }
        self.layouts.iter().find(|l| l.entities.contains(h)).map(|l| Space::Paper(l.name.clone()))
    }
    pub fn modify_entity<F: FnOnce(&mut Entity)>(&mut self, h: Handle, f: F) -> Result<()> {
        let sp = self.space_of(h).ok_or(DocError::NoEntity(h))?;
        let store = self.space_mut(&sp).ok_or(DocError::NoEntity(h))?;
        if store.modify(h, f) { Ok(()) } else { Err(DocError::NoEntity(h)) }
    }
    pub fn remove_entity(&mut self, h: Handle) -> Option<std::sync::Arc<Entity>> {
        let sp = self.space_of(h)?;
        self.space_mut(&sp)?.remove(h)
    }

    /// Add an entity to a space with a new handle, using the given common properties.
    pub fn add(&mut self, space: &Space, common: Common, kind: EntityKind) -> Result<Handle> {
        let h = self.new_handle();
        self.ensure_layer(&common.layer);
        let store = self.space_mut(space).ok_or_else(|| DocError::Invalid(format!("no such space {space:?}")))?;
        store.push(Entity { handle: h, common, kind });
        Ok(h)
    }

    /// Effective visibility of an entity (its own flag, its layer on/thawed, not hidden by object
    /// isolation, on the current storey). Ghost-storey objects are not visible here: they are only
    /// drawn and snapped to, see [`Drawing::is_ghost`].
    pub fn is_visible(&self, e: &Entity) -> bool {
        e.common.visible
            && self.layer(&e.common.layer).is_none_or(Layer::visible)
            && !self.is_hidden_object(e.handle)
            && self.storey_view(e) == StoreyView::Current
    }

    /// Whether ISOLATEOBJECTS / HIDEOBJECTS hid `h` for this session.
    pub fn is_hidden_object(&self, h: Handle) -> bool {
        !self.hidden_objects.is_empty() && self.hidden_objects.contains(&h)
    }

    /// Whether an entity counts in the extents: as AutoCAD 2024 counts it for ZOOM Extents and
    /// EXTMIN/EXTMAX, on a layer that is off too, but not on a frozen one.
    /// Only the current storey's objects count.
    pub fn in_extents(&self, e: &Entity) -> bool {
        self.in_storey_extents(e) && self.storey_view(e) == StoreyView::Current
    }

    /// [`Drawing::in_extents`] whatever the object's storey.
    fn in_storey_extents(&self, e: &Entity) -> bool {
        e.common.visible && self.layer(&e.common.layer).is_none_or(|l| !l.frozen) && !self.is_hidden_object(e.handle)
    }

    /// Whether `e` is a layout's own viewport ([`Viewport::is_sheet`]) in paper space `space`: it
    /// is left out of that space's extents.
    pub fn is_sheet_viewport(space: &Space, e: &Entity) -> bool {
        matches!(space, Space::Paper(_)) && matches!(&e.kind, EntityKind::Viewport(v) if v.is_sheet())
    }

    /// Bounds of the entities in a space that count in its extents ([`Drawing::in_extents`]); a
    /// layout's own viewport (id 1) is not one of them.
    pub fn extents(&self, space: &Space) -> cadcraft_geom::Bounds2 {
        self.extents_where(space, |e| self.in_extents(e))
    }

    /// [`Drawing::extents`] with the blueprint: what a view fitted to the drawing shows.
    pub fn view_extents(&self, space: &Space) -> cadcraft_geom::Bounds2 {
        self.extents_where(space, |e| self.in_storey_extents(e) && self.storey_view(e) != StoreyView::Hidden)
    }

    /// [`Drawing::extents`] over every storey: what a file's `$EXTMIN` and `$EXTMAX` say, for
    /// programs that show all of them.
    pub fn file_extents(&self, space: &Space) -> cadcraft_geom::Bounds2 {
        self.extents_where(space, |e| self.in_storey_extents(e))
    }

    fn extents_where(&self, space: &Space, counts: impl Fn(&Entity) -> bool) -> cadcraft_geom::Bounds2 {
        let mut b = cadcraft_geom::Bounds2::EMPTY;
        // One block-bounds cache for the whole space: every reference to a block reuses its
        // measured contents instead of measuring the definition again.
        let mut cache = BlockBoundsCache::default();
        if let Some(store) = self.space(space) {
            for e in store.iter() {
                if counts(e) && !Self::is_sheet_viewport(space, e) {
                    b = b.union(&extent_bounds_cached(self, e, &mut cache));
                }
            }
        }
        b
    }

    /// Total entity count across model and paper space.
    pub fn entity_count(&self) -> usize {
        self.model.len() + self.layouts.iter().map(|l| l.entities.len()).sum::<usize>()
    }

    /// Next unused anonymous block name with the given prefix (e.g. `*D`).
    pub fn anonymous_block_name(&self, prefix: &str) -> String {
        let mut i = 1usize;
        loop {
            let n = format!("{prefix}{i}");
            if self.block(&n).is_none() || i > 1_000_000 {
                return n;
            }
            i += 1;
        }
    }
}

mod anno;
pub use anno::*;

#[cfg(test)]
mod tests;
