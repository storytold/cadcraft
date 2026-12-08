use cadcraft_geom::Bounds2;

use cadcraft_geom::Vec3;

use super::{Deserialize, Serialize, Vec2};

/// A view of a space: world centre (on the XY plane) and visible height in drawing units, the
/// view twist (VIEWTWIST, DVIEW TWist): how far the view is turned on screen, in radians
/// counterclockwise (the drawing appears turned by `twist`; 0 is the plain plan view), and the
/// view direction (VIEWDIR: from the centre toward the viewer; `+Z` is the plan view).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub center: Vec2,
    pub height: f64,
    #[serde(default)]
    pub twist: f64,
    #[serde(default = "plan_dir")]
    pub dir: Vec3,
}

fn plan_dir() -> Vec3 {
    cadcraft_geom::PLAN_DIR
}

impl Default for View {
    fn default() -> Self {
        View::plan(Vec2::new(6.0, 4.5), 10.0, 0.0)
    }
}

impl View {
    /// A plan view (looking down onto the XY plane).
    pub const fn plan(center: Vec2, height: f64, twist: f64) -> Self {
        View { center, height, twist, dir: cadcraft_geom::PLAN_DIR }
    }
    /// True when this view looks straight down onto the XY plane.
    pub fn is_plan(&self) -> bool {
        cadcraft_geom::is_plan_dir(self.dir)
    }
    /// The camera this view's direction and twist describe.
    pub fn camera(&self) -> cadcraft_geom::Camera3D {
        cadcraft_geom::Camera3D::from_view(self.dir, self.twist)
    }
    /// A screen offset (drawing units, x right, y up) as the offset on the XY plane it shows.
    pub fn screen_to_world(&self, d: Vec2) -> Vec2 {
        if self.is_plan() { d.rotate(-self.twist) } else { self.camera().xy_unprojection().apply_vec(d) }
    }
    /// An offset on the XY plane as the screen offset it makes (drawing units, x right, y up).
    pub fn world_to_screen(&self, d: Vec2) -> Vec2 {
        if self.is_plan() { d.rotate(self.twist) } else { self.camera().xy_projection().apply_vec(d) }
    }
    /// Box `b` (world) as a view with `frame`'s direction and twist shows it: the world centre of
    /// the box it makes on screen, and that box's width and height ([`Self::twisted_box`] for a
    /// plan view).
    pub fn framed_box(b: Bounds2, frame: &View) -> (Vec2, f64, f64) {
        if frame.is_plan() {
            return Self::twisted_box(b, frame.twist);
        }
        // A linear projection keeps the box's centre at the centre of the box it makes on screen,
        // even when the view sees the XY plane edge-on (and the projection can't be inverted).
        let screen = Bounds2::from_points(b.corners().map(|p| frame.world_to_screen(p)));
        (b.center(), screen.width(), screen.height())
    }
    /// This view seen from `cam` (its direction and twist), keeping centre and height.
    pub fn with_camera(self, cam: &cadcraft_geom::Camera3D) -> Self {
        let (dir, twist) = cam.to_view();
        View { dir, twist, ..self }
    }
    /// Box `b` (world) as a view turned by `twist` shows it: the world centre of the box it
    /// makes on screen, and that box's width and height (`b`'s own when there is no twist).
    pub fn twisted_box(b: Bounds2, twist: f64) -> (Vec2, f64, f64) {
        if twist == 0.0 || !twist.is_finite() {
            return (b.center(), b.width(), b.height());
        }
        let r = Bounds2::from_points(b.corners().map(|p| p.rotate(twist)));
        (r.center().rotate(-twist), r.width(), r.height())
    }
}

pub(crate) fn usable_view(v: &View) -> bool {
    v.center.is_finite() && v.height.is_finite() && v.height > 1e-12 && v.twist.is_finite() && v.dir.is_finite()
}

/// The view drawing `d` was saved at, when it records a usable one: OPEN opens on it, and nothing
/// after the open (resolving xrefs, the UI's first frame) fits the extents over it.
pub(crate) fn saved_view(d: &cadcraft_doc::Drawing) -> Option<View> {
    d.header.saved_view().map(|(center, height)| View::plan(center, height, 0.0)).filter(usable_view)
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
