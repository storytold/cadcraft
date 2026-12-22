use cadcraft_geom::Bounds2;

use super::{Deserialize, Serialize, Vec2};

/// A 2D view of a space: world centre and visible height in drawing units, and the view twist
/// (VIEWTWIST, DVIEW TWist): how far the view is turned on screen, in radians counterclockwise
/// (the drawing appears turned by `twist`; 0 is the plain plan view).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub center: Vec2,
    pub height: f64,
    #[serde(default)]
    pub twist: f64,
}

impl Default for View {
    fn default() -> Self {
        View { center: Vec2::new(6.0, 4.5), height: 10.0, twist: 0.0 }
    }
}

impl View {
    /// Box `b` (world) as a view turned by `twist` shows it: the world centre of the box it
    /// makes on screen, and that box's width and height (`b`'s own when there is no twist).
    pub fn twisted_box(b: Bounds2, twist: f64) -> (Vec2, f64, f64) {
        if twist == 0.0 || !twist.is_finite() {
            return (b.center(), b.width(), b.height());
        }
        let r = Bounds2::from_points(b.corners().map(|p| p.rotate(twist)));
        (r.center().rotate(-twist), r.width(), r.height())
    }

    /// [`Self::twisted_box`] of `b`, when every corner of `b`, turned by `twist`, is a finite
    /// number and so are the width and height of the box they make. Near the limits of an f64 a
    /// margin or the turn overflows corners, and `twisted_box` drops them; finite corners more
    /// than `f64::MAX` apart make a span that `Bounds2` caps at `f64::MAX`. Either way what is
    /// left is not `b`'s box (none of it, part of it, or a narrower one), and no fit should use
    /// it (#3812).
    pub fn twisted_box_whole(b: Bounds2, twist: f64) -> Option<(Vec2, f64, f64)> {
        if b.is_empty() {
            return None;
        }
        let turned = b.corners().map(|p| p.rotate(twist));
        let r = Bounds2::from_points(turned);
        let whole = turned.iter().all(|p| p.is_finite()) && (r.max.x - r.min.x).is_finite() && (r.max.y - r.min.y).is_finite();
        whole.then(|| Self::twisted_box(b, twist))
    }
}

/// What ZOOM says when the box it fits is too large for a view: the view stays (#3812).
pub(crate) const ZOOM_TOO_LARGE: &str = "Too large to fit in the view; the view is unchanged.";
/// What ZOOM says when the view it asks for is too small to keep, as in a locked viewport at a
/// large scale: the view stays.
pub(crate) const ZOOM_TOO_SMALL: &str = "Too small to show in the view; the view is unchanged.";
/// What OPEN, and the xref pass after it, say when the drawing is too large for a view.
pub(crate) const OPEN_TOO_LARGE: &str = "The drawing is too large to fit in the view.";

/// Why a view was refused (see [`crate::DocState::try_set_view`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// Its centre, height or twist is not a number a view can hold.
    TooLarge,
    /// Its height is 1e-12 or less.
    TooSmall,
}

impl Refused {
    /// Why `v` can't be shown, or None when it can.
    pub(crate) fn of(v: &View) -> Option<Self> {
        if usable_view(v) {
            None
        } else if v.center.is_finite() && v.height.is_finite() && v.twist.is_finite() {
            Some(Refused::TooSmall)
        } else {
            Some(Refused::TooLarge)
        }
    }
    /// What ZOOM says for it.
    pub(crate) fn zoom_message(self) -> &'static str {
        match self {
            Refused::TooLarge => ZOOM_TOO_LARGE,
            Refused::TooSmall => ZOOM_TOO_SMALL,
        }
    }
}

/// `fit` with `margin` to spare (1.1 is 10%), or without it when the margin alone would take the
/// height past what a number holds: a box a view can hold is fitted, at the limit with no room
/// to spare, rather than refused for its margin. The margins of OPEN and ZOOM Extents then don't
/// decide which boxes are refused. What they fit (the model's extents, or the current space's),
/// the canvas they divide by (the session's size, or the viewport's aspect) and a viewport's
/// scale, applied after, still differ.
pub(crate) fn with_margin(fit: f64, margin: f64) -> f64 {
    let h = fit * margin;
    if h.is_finite() { h } else { fit }
}

/// The view OPEN frames extents `ext` with on a `px` canvas (width, height) in a view turned by
/// `twist`: 10% to spare (as the DXF writer's view for a drawing that stores none), at least
/// 1e-6 high. None when `ext` is empty or a number can't hold the view.
pub(crate) fn open_fit(ext: Bounds2, twist: f64, px: (f64, f64)) -> Option<View> {
    let (center, w, h) = View::twisted_box_whole(ext, twist)?;
    // Divide before multiplying: `w * px.1` overflowed for drawings wider than f64::MAX / px.1.
    let v = View { center, height: with_margin(h.max(w / px.0.max(1.0) * px.1), 1.1).max(1e-6), twist };
    usable_view(&v).then_some(v)
}

/// The view a new drawing starts with: an A3 sheet for a metric one.
pub(crate) fn start_view(metric: bool) -> View {
    if metric { View { center: Vec2::new(210.0, 148.5), height: 297.0, twist: 0.0 } } else { View::default() }
}

/// Whether `v` is a [`start_view`], which shows nothing anyone chose to look at.
pub(crate) fn is_start_view(v: &View) -> bool {
    [true, false].map(start_view).iter().any(|s| s.center == v.center && s.height == v.height)
}

pub(crate) fn usable_view(v: &View) -> bool {
    v.center.is_finite() && v.height.is_finite() && v.height > 1e-12 && v.twist.is_finite()
}

/// The view drawing `d` was saved at, when it records a usable one: OPEN opens on it, and nothing
/// after the open (resolving xrefs, the UI's first frame) fits the extents over it.
pub(crate) fn saved_view(d: &cadcraft_doc::Drawing) -> Option<View> {
    d.header.saved_view().map(|(center, height)| View { center, height, twist: 0.0 }).filter(usable_view)
}

/// The part of its sheet layout `l` was saved showing: the centre and height of its own
/// paper-space viewport (id 1, [`cadcraft_doc::Viewport::is_sheet`]), when usable. A layout
/// without one, or with an unusable one, has no saved view.
pub(crate) fn sheet_view(l: &cadcraft_doc::Layout) -> Option<View> {
    l.entities
        .iter()
        .find_map(|e| match &e.kind {
            cadcraft_doc::EntityKind::Viewport(v) if v.is_sheet() => Some(View { center: v.center.xy(), height: v.height, twist: 0.0 }),
            _ => None,
        })
        .filter(usable_view)
}

/// Tiled model viewports (VPORTS): the session side of the drawing's `*Active` configuration.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelTiles {
    /// The tile corners these views belong to (when the drawing's tiles change, by VPORTS or
    /// undo, its views take over).
    pub rects: Vec<(Vec2, Vec2)>,
    /// Each tile's view; the current tile shows the model space view itself.
    pub views: Vec<View>,
    /// The current tile.
    pub active: usize,
}

/// One tile of the model space drawing area, for the UI ([`Session::model_tiles`]): its corners
/// as fractions of the drawing area (0,0 lower left) and its view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelTile {
    pub min: Vec2,
    pub max: Vec2,
    pub view: View,
    pub active: bool,
}
