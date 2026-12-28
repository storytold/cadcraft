use super::{Deserialize, Serialize, Vec2, snap};

/// Session-level drafting settings. [`Session::drafting_settings`] supplies the active drawing's
/// snap/grid spacing in the corresponding fields for UI and JSON consumers.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub osmode: u32,
    pub orthomode: bool,
    pub polarmode: bool,
    /// POLARANG (radians).
    pub polarang: f64,
    pub gridmode: bool,
    pub snapmode: bool,
    /// SNAPUNIT in a drafting settings snapshot; stored in the drawing header.
    pub snapunit: Vec2,
    /// OSNAPHATCH: object snaps find hatch objects (off by default, as in AutoCAD).
    pub osnaphatch: bool,
    /// OSNAPZ: an object snap gives the point the current elevation (on) instead of the Z of the
    /// object it snapped to (off, the default, as in AutoCAD).
    pub osnapz: bool,
    /// GRIDUNIT in a drafting settings snapshot; zero components follow SNAPUNIT.
    pub gridunit: Vec2,
    /// Major grid line every N minor lines (GRIDMAJOR).
    pub gridmajor: u32,
    /// ZOOMFACTOR: by how many percent one mouse wheel notch zooms (3..=100).
    pub zoomfactor: u32,
    /// ZOOMWHEEL: `false` (0, the default) a forward wheel turn zooms in; `true` (1) it zooms out.
    pub zoomwheel: bool,
    /// MEASUREINIT: the units of a new drawing made without a template (NEW, QNEW and the first
    /// drawing at startup): `false` (0, the default) imperial, `true` (1) metric.
    pub measureinit: bool,
    /// QNEWTEMPLATE: the template file NEW and QNEW start from when no template is named
    /// ("" = none, a blank drawing). A profile setting: it is kept across restarts.
    pub qnewtemplate: String,
    /// DIMLAYER: the layer new dimensions go on ("" = the current layer). A profile setting; a
    /// layer the drawing lacks is made when the first dimension needs it.
    pub dimlayer: String,
    /// -VIEW sEttings > Layer snapshot: named views save the layer settings with them.
    pub view_layer_snapshot: bool,
    /// -LAYER stAte Save: the properties a new layer state restores (its mask), as the last Save
    /// left them. AutoCAD 2024 keeps these toggles in the registry from one Save to the next
    /// (measured); Edit doesn't change them.
    pub layer_state_mask: u32,
    pub dynmode: bool,
    /// DYNDIGRIP: which dimensions grip dimensional input shows while a grip is stretched (bits:
    /// 1 resulting length, 2 length change, 4 absolute angle, 8 angle change, 16 radius); read
    /// when DYNDIVIS = 2.
    pub dyndigrip: u32,
    /// DYNDIVIS: how many of them: 0 the first, 1 the first two (default), 2 all DYNDIGRIP asks for.
    pub dyndivis: u8,
    /// DYNPIFORMAT = 1: Dynamic Input shows second and next points as Cartesian `x,y` instead of
    /// polar `distance<angle` (the default).
    pub dynpi_cartesian: bool,
    /// DYNPICOORDS = 1: second and next points typed into Dynamic Input are absolute instead of
    /// relative to the last point (the default).
    pub dynpi_absolute: bool,
    /// DYNPROMPT: Dynamic Input shows the prompt beside the cursor, and Down Arrow opens the
    /// prompt's options there (on by default).
    pub dynprompt: bool,
    pub lwdisplay: bool,
    /// TRANSPARENCYDISPLAY: draw objects with their transparency on screen (on by default).
    pub transparency_display: bool,
    /// PLOTTRANSPARENCYOVERRIDE: 0 never plots transparency, 1 (default) uses the page setup's or
    /// the Plot dialog's "Plot transparency", 2 always plots it.
    pub plot_transparency_override: u8,
    /// Selection cycling on (the status-bar toggle, the sign of SELECTIONCYCLING).
    pub selection_cycling: bool,
    /// What selection cycling shows over overlapping objects (SELECTIONCYCLING's magnitude): 0
    /// nothing, 1 a badge, 2 (default) the badge and a list to pick from on a click.
    pub selection_cycling_display: u8,
    /// SELECTSIMILARMODE: what SELECTSIMILAR matches besides the object type (bits: 1 colour,
    /// 2 layer, 4 linetype, 8 linetype scale, 16 lineweight, 32 plot style, 64 object style,
    /// 128 name).
    pub selectsimilarmode: u32,
    pub otrack: bool,
    /// PICKBOX in pixels.
    pub pickbox: f64,
    /// APERTURE in pixels.
    pub aperture: f64,
    pub pickfirst: bool,
    /// ACADLSPASDOC: acad.lsp loads into every drawing, not once per session.
    pub acadlspasdoc: bool,
    /// CMDECHO: kept for routines that switch command echo around their commands; no command reads it yet.
    pub cmdecho: bool,
    /// FILEDIA: kept for routines that switch file dialogs off around a script; no command reads it yet.
    pub filedia: bool,
    pub pickadd: bool,
    /// COPYMODE: COPY makes one copy and ends (true, 1), or copies until Enter (false, 0).
    pub copymode: bool,
    /// PROXYOBJECTSIMPORT: what a drawing's proxies (custom objects, drawn from their proxy graphics)
    /// become as it opens: 0 they stay as read, 1 ordinary objects, 2 one block each. CADCraft only,
    /// and 0 by default: saving then writes the pictures in place of the custom objects.
    pub proxy_objects_import: u8,
    /// PICKDRAG: false = two-click windows (0), true = clicks or dragging (2).
    /// Drag-only mode (1) is not supported yet.
    pub pickdrag: bool,
    /// MBUTTONPAN: the middle button pans the view and a double middle click zooms to the
    /// extents (1); off (0), a middle click opens the object snap menu at the cursor instead.
    pub mbuttonpan: bool,
    /// PICKDESELECT: with no command running and objects selected, a click on empty space clears
    /// the selection (true, 1) instead of starting a selection window (false, 0). CADCraft only.
    pub pickdeselect: bool,
    /// PICKSTYLE: bit 1 picks whole selectable groups ([`cmd::groups`]), bit 2 picks an
    /// associative hatch's boundary objects with it.
    pub pickstyle: u8,
    /// GROUPDISPLAYMODE: how groups are displayed when selected:
    /// 0 individual object grips only, 1 single center grip and bounding box, 2 both (default).
    pub groupdisplaymode: u8,
    pub gripsize: f64,
    pub cursorsize: f64,
    /// MAXARRAY: the most objects one array command creates (items × selected objects).
    pub maxarray: u64,
    /// SNAPSTYL 1: isometric snap and grid, ortho and crosshair along the isometric plane's axes.
    pub isodraft: bool,
    /// SNAPISOPAIR: the current isometric plane (ISOPLANE, F5).
    pub isoplane: snap::iso::IsoPlane,
    pub annoallvisible: bool,
    pub annoautoscale: bool,
    /// QPMODE: show the Quick Properties palette when objects are selected.
    pub qpmode: bool,
    /// HIGHLIGHT: selected objects are highlighted (their grips show either way). Not saved:
    /// every session starts with it on, as in AutoCAD, so it can't stay off unnoticed.
    pub highlight: bool,
    /// SELECTIONEFFECT: how selected objects are highlighted: 0 dashed, 1 redrawn in the
    /// selection colour.
    pub selectioneffect: u8,
    /// SELECTIONPREVIEW bits: the object under the cursor is highlighted (1) when no command is
    /// active, (2) when a command asks for objects.
    pub selectionpreview: u8,
    /// SELECTIONANNODISPLAY: a selected annotative object also shows faded at its other scales.
    pub selectionannodisplay: bool,
    /// PREVIEWEFFECT: how that object is highlighted: 0 dashed, 1 thicker, 2 dashed and thicker.
    pub previeweffect: u8,
    /// PREVIEWFILTER bits: objects the cursor never highlights: 1 on locked layers, 2 xrefs,
    /// 4 tables, 8 multiline text, 16 hatches, 32 in groups.
    pub previewfilter: u8,
    /// GRIPS: selected objects show their grips (0 off; AutoCAD's 2, more grips on polylines,
    /// shows them as 1 does).
    pub grips: u8,
    /// GRIPOBJLIMIT: no grips while more objects than this are selected (0: no limit).
    pub gripobjlimit: u32,
    /// SELECTIONAREA: the selection window and crossing areas are filled.
    pub selectionarea: bool,
    /// WINDOWAREACOLOR, CROSSINGAREACOLOR: their colours (ACI 1-255).
    pub windowareacolor: u8,
    pub crossingareacolor: u8,
    /// SELECTIONAREAOPACITY: their opacity, 0-100.
    pub selectionareaopacity: u8,
    /// POLARMODE bits ([`snap::tracking::polarmode`]); polar tracking itself is on while
    /// `polarmode` is (AUTOSNAP bit 8, F10).
    pub polar_flags: u32,
    /// POLARADDANG: additional polar tracking angles (radians), used with POLARMODE bit 4.
    pub polaraddang: Vec<f64>,
    /// SNAPTYPE 1: snap mode (F9) snaps along tracking paths at POLARDIST steps (PolarSnap)
    /// instead of to the grid.
    pub polarsnap: bool,
    /// POLARDIST: the PolarSnap step; 0 uses the snap X spacing.
    pub polardist: f64,
    /// The current UCS's X axis, radians from world +X: ortho, polar and object snap tracking
    /// work along the UCS axes. Filled in by [`Session::drafting_settings`]; not a setting.
    #[serde(skip)]
    pub ucs_angle: f64,
    /// AUDITCTL: 1 creates an audit report (.adt) file when AUDIT is run (default: 0).
    pub auditctl: bool,
    /// ATTREQ: 0 inserts blocks with their attributes' default values instead of asking for them
    /// (default: 1).
    pub attreq: bool,
    /// ATTDIA: INSERT typed or from a menu asks for attribute values in the Edit Attributes
    /// dialog; on by default, as in AutoCAD (Initial value 1).
    pub attdia: bool,
    /// TEXTEVAL: 1 lets a routine's input be read as LISP where it would be text (default: 0).
    /// Kept for routines that switch it around their prompts; no prompt reads it yet.
    pub texteval: bool,
    /// AUTOSNAP bit 1: the AutoSnap marker is drawn at the snap point.
    pub autosnap_marker: bool,
    /// AUTOSNAP bit 2: the AutoSnap tooltip names the snap ("Endpoint").
    pub autosnap_tooltip: bool,
    /// AUTOSNAP bit 4: the magnet locks the crosshair onto the snap point.
    pub autosnap_magnet: bool,
    /// AUTOSNAP bit 32: the AutoTrack tooltips (polar, object snap tracking, ortho).
    pub autotrack_tooltip: bool,
    /// APBOX: the aperture box is drawn around the pointer while object snaps run at a point
    /// prompt, the reach of the snap search.
    pub apbox: bool,
}

impl Settings {
    /// AUTOSNAP: 1 marker, 2 tooltip, 4 magnet, 8 polar tracking (F10), 16 object snap tracking
    /// (F11), 32 AutoTrack tooltips.
    pub fn autosnap(&self) -> u32 {
        u32::from(self.autosnap_marker)
            | u32::from(self.autosnap_tooltip) << 1
            | u32::from(self.autosnap_magnet) << 2
            | u32::from(self.polarmode) << 3
            | u32::from(self.otrack) << 4
            | u32::from(self.autotrack_tooltip) << 5
    }

    /// Set every AUTOSNAP bit from `bits` (0–63).
    pub fn set_autosnap(&mut self, bits: u32) {
        self.autosnap_marker = bits & 1 != 0;
        self.autosnap_tooltip = bits & 2 != 0;
        self.autosnap_magnet = bits & 4 != 0;
        self.polarmode = bits & 8 != 0;
        self.otrack = bits & 16 != 0;
        self.autotrack_tooltip = bits & 32 != 0;
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            osmode: 4133,
            orthomode: false,
            polarmode: true,
            polarang: std::f64::consts::FRAC_PI_2,
            gridmode: true,
            snapmode: false,
            snapunit: Vec2::new(0.5, 0.5),
            osnaphatch: false,
            osnapz: false,
            gridunit: Vec2::new(0.5, 0.5),
            gridmajor: 5,
            zoomfactor: 60,
            zoomwheel: false,
            measureinit: false,
            qnewtemplate: String::new(),
            dimlayer: String::new(),
            view_layer_snapshot: true,
            layer_state_mask: cadcraft_doc::LayerState::ALL,
            dynmode: true,
            dyndigrip: 31,
            dyndivis: 1,
            dynpi_cartesian: false,
            dynpi_absolute: false,
            dynprompt: true,
            lwdisplay: false,
            transparency_display: true,
            plot_transparency_override: 1,
            selection_cycling: false,
            selection_cycling_display: 2,
            selectsimilarmode: 130,
            otrack: true,
            pickbox: 3.0,
            aperture: 10.0,
            pickfirst: true,
            acadlspasdoc: false,
            cmdecho: true,
            filedia: true,
            pickadd: true,
            copymode: false,
            proxy_objects_import: 0,
            pickdrag: true,
            mbuttonpan: true,
            pickdeselect: false,
            pickstyle: 1,
            groupdisplaymode: 2,
            gripsize: 5.0,
            cursorsize: 5.0,
            maxarray: 100_000,
            isodraft: false,
            isoplane: snap::iso::IsoPlane::Left,
            annoallvisible: true,
            annoautoscale: false,
            qpmode: false,
            highlight: true,
            selectioneffect: 1,
            selectionpreview: 3,
            selectionannodisplay: true,
            previeweffect: 2,
            previewfilter: 3,
            grips: 1,
            gripobjlimit: 100,
            selectionarea: true,
            windowareacolor: 150,
            crossingareacolor: 100,
            selectionareaopacity: 25,
            polar_flags: 0,
            polaraddang: Vec::new(),
            polarsnap: false,
            polardist: 0.0,
            ucs_angle: 0.0,
            auditctl: false,
            attreq: true,
            attdia: true,
            texteval: false,
            autosnap_marker: true,
            autosnap_tooltip: true,
            autosnap_magnet: true,
            autotrack_tooltip: true,
            apbox: false,
        }
    }
}
