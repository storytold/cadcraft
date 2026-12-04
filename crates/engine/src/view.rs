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
    /// number. Near the limits of an f64 a margin or the turn overflows corners, and
    /// `twisted_box` drops them: what is left is not `b`'s box (none of it, or part of it), and
    /// no fit should use it (#3812).
    pub fn twisted_box_whole(b: Bounds2, twist: f64) -> Option<(Vec2, f64, f64)> {
        (!b.is_empty() && b.corners().iter().all(|p| p.rotate(twist).is_finite())).then(|| Self::twisted_box(b, twist))
    }
}

/// What ZOOM says when the box it fits is too large for a view: the view stays (#3812).
pub(crate) const ZOOM_TOO_LARGE: &str = "Too large to fit in the view; the view is unchanged.";
/// What OPEN, and the xref pass after it, say when the drawing is too large for a view.
pub(crate) const OPEN_TOO_LARGE: &str = "The drawing is too large to fit in the view.";

/// The view OPEN frames extents `ext` with on a `px` canvas (width, height) in a view turned by
/// `twist`: 10% to spare, at least 1e-6 high. None when `ext` is empty or a number can't hold
/// the view.
pub(crate) fn open_fit(ext: Bounds2, twist: f64, px: (f64, f64)) -> Option<View> {
    let (center, w, h) = View::twisted_box_whole(ext, twist)?;
    // Divide before multiplying: `w * px.1` overflowed for drawings wider than f64::MAX / px.1.
    let v = View { center, height: (h.max(w / px.0.max(1.0) * px.1) * 1.1).max(1e-6), twist };
    usable_view(&v).then_some(v)
}

pub(crate) fn usable_view(v: &View) -> bool {
    v.center.is_finite() && v.height.is_finite() && v.height > 1e-12 && v.twist.is_finite()
}

/// The view drawing `d` was saved at, when it records a usable one: OPEN opens on it, and nothing
/// after the open (resolving xrefs, the UI's first frame) fits the extents over it.
pub(crate) fn saved_view(d: &cadcraft_doc::Drawing) -> Option<View> {
    d.header.saved_view().map(|(center, height)| View { center, height, twist: 0.0 }).filter(usable_view)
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
