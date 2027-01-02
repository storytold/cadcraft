use cadcraft_geom::Mat3;

use super::common::{Handle, RawTag};
use super::{Color, Deserialize, Serialize, Vec2, Vec3, standard, yes};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Viewport {
    pub center: Vec3,
    pub width: f64,
    pub height: f64,
    pub view_center: Vec2,
    pub view_height: f64,
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub frozen_layers: Vec<String>,
    /// Per-viewport layer colour overrides (VP Color in the Layer Properties Manager).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layer_colors: Vec<(String, Color)>,
    /// The paper-space entity whose outline clips the viewport (a closed polyline, circle,
    /// ellipse or spline; DXF group 340). `None`: the rectangle `center`/`width`/`height`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<Handle>,
    /// Display on (MVIEW ON/OFF). An off viewport shows its border but no model space.
    #[serde(default = "yes")]
    pub on: bool,
    /// The viewport's own UCS (DXF groups 110–112, 79, 146, 345, 346), the one it keeps while
    /// `ucs_per_viewport` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ucs: Option<ViewportUcs>,
    /// UCS per viewport (UCSVP, DXF group 71): the viewport keeps its own UCS instead of
    /// following the current one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ucs_per_viewport: bool,
    /// The viewport's groups CADCraft doesn't model (snap, grid, lens and clipping, render mode,
    /// plot style sheet, shade plot, visual style, background, lighting…), as read: written back
    /// on save and carried by copies, their references pointed at what they named.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<RawTag>,
    /// The view twist (DVIEW TWist inside the viewport; DXF group 51): radians counterclockwise,
    /// the model view seen through the viewport is turned on the sheet by it. 0 is untwisted.
    #[serde(default, skip_serializing_if = "is_zero_twist")]
    pub twist: f64,
    /// The viewport looks at the model from straight below (view direction (0,0,-1), DXF groups
    /// 16/26/36), so it shows it mirrored left to right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_below: bool,
}
fn is_zero_twist(v: &f64) -> bool {
    *v == 0.0
}
impl Viewport {
    /// Whether this is a layout's own paper-space viewport (DXF group 69 = 1), the one that stands
    /// for the sheet itself. Its frame says nothing about where content is (some programs centre
    /// it on 0,0), so it is not content for extents.
    pub fn is_sheet(&self) -> bool {
        self.id == 1
    }
    /// The view twist, usable: 0 when it isn't finite.
    pub fn view_twist(&self) -> f64 {
        if self.twist.is_finite() { self.twist } else { 0.0 }
    }
    /// Paper units per model unit.
    pub fn scale(&self) -> f64 {
        self.height / self.view_height
    }
    /// Where model point `m` is on the sheet: `center + scale · R(twist)(m − view_center)`, the
    /// offset from the view centre mirrored first in a view from below.
    pub fn model_to_paper(&self, m: Vec2) -> Vec2 {
        self.center.xy() + self.seen(m - self.view_center).rotate(self.view_twist()) * self.scale()
    }
    /// A model offset as the view direction shows it (its own inverse).
    fn seen(&self, v: Vec2) -> Vec2 {
        if self.from_below { Vec2::new(-v.x, v.y) } else { v }
    }
    /// The model point at sheet point `p` (the inverse of [`Viewport::model_to_paper`]).
    pub fn paper_to_model(&self, p: Vec2) -> Vec2 {
        self.view_center + self.seen(((p - self.center.xy()) / self.scale()).rotate(-self.view_twist()))
    }
    /// [`Viewport::model_to_paper`] as a matrix.
    pub fn model_to_paper_matrix(&self) -> Mat3 {
        let s = self.scale();
        Mat3::translate(self.center.xy())
            .then_before(Mat3::scale(s, s))
            .then_before(Mat3::rotate(self.view_twist()))
            .then_before(Mat3::scale(if self.from_below { -1.0 } else { 1.0 }, 1.0))
            .then_before(Mat3::translate(-self.view_center))
    }
}

/// A layout viewport's own UCS.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewportUcs {
    pub origin: Vec3,
    pub x_axis: Vec3,
    pub y_axis: Vec3,
    /// Elevation (DXF group 146).
    #[serde(default)]
    pub elevation: f64,
    /// Orthographic type (DXF group 79): 0 none, 1 top, 2 bottom, 3 front, 4 back, 5 left, 6 right.
    #[serde(default)]
    pub ortho: u8,
    /// The named UCS it is, by UCS table name (DXF group 345).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named: Option<String>,
    /// The UCS an orthographic one is based on, by UCS table name (DXF group 346); none: the WCS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

impl Default for Viewport {
    fn default() -> Self {
        Viewport {
            center: Vec3::ZERO,
            width: 1.0,
            height: 1.0,
            view_center: Vec2::ZERO,
            view_height: 1.0,
            id: 0,
            locked: false,
            frozen_layers: Vec::new(),
            layer_colors: Vec::new(),
            clip: None,
            on: true,
            ucs: None,
            ucs_per_viewport: false,
            extra: Vec::new(),
            twist: 0.0,
            from_below: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    pub insert: Vec3,
    /// One pixel's width (U) and height (V) vectors in drawing units.
    pub u: Vec3,
    pub v: Vec3,
    /// Image size in pixels.
    pub size: Vec2,
    /// The image file (its IMAGEDEF object's path).
    pub path: String,
    /// The image definition's name (its key in the drawing's image dictionary).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Clip boundary in pixel coordinates (y down, counted from pixel centres: the centre of the
    /// top-left pixel is the origin, so the whole image is -0.5 to size - 0.5): two opposite
    /// corners of a rectangle, or a polygon's vertices. Empty: the whole image.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clip: Vec<Vec2>,
    /// The clip boundary is applied.
    #[serde(default)]
    pub clipping: bool,
    /// Display flags: 1 show the image, 2 show it when not aligned with the screen, 4 use the
    /// clip boundary, 8 transparency on.
    #[serde(default = "image_display")]
    pub display: u16,
    /// Brightness, contrast and fade, 0..=100.
    #[serde(default = "image_fifty")]
    pub brightness: u8,
    #[serde(default = "image_fifty")]
    pub contrast: u8,
    #[serde(default)]
    pub fade: u8,
    /// The definition's default size of one pixel and its resolution unit (0 none, 2 cm, 5 inch).
    #[serde(default = "image_pixel")]
    pub pixel_size: Vec2,
    #[serde(default)]
    pub resolution_units: u8,
}

impl Image {
    /// The corners of the picture: lower left (the insertion point), lower right, upper right, upper left.
    pub fn corners(&self) -> [Vec2; 4] {
        let o = self.insert.xy();
        let u = self.u.xy() * self.size.x;
        let v = self.v.xy() * self.size.y;
        [o, o + u, o + u + v, o + v]
    }
}

fn image_display() -> u16 {
    7
}

fn image_fifty() -> u8 {
    50
}

fn image_pixel() -> Vec2 {
    Vec2::new(1.0, 1.0)
}

impl Default for Image {
    fn default() -> Self {
        Image {
            insert: Vec3::ZERO,
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(1.0, 1.0),
            path: String::new(),
            name: String::new(),
            clip: Vec::new(),
            clipping: false,
            display: image_display(),
            brightness: image_fifty(),
            contrast: image_fifty(),
            fade: 0,
            pixel_size: image_pixel(),
            resolution_units: 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableCell {
    pub text: String,
    #[serde(default)]
    pub merged: Option<(u32, u32)>,
    /// The cell's own cell style; empty: its row's.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub style: String,
    /// A formula (`=Sum(A1:B3)`); `text` holds its value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    /// The cell's own text height (DXF 140 in the cell record), before the table's scale;
    /// `None`: its cell style's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_height: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    pub insert: Vec3,
    pub col_widths: Vec<f64>,
    pub row_heights: Vec<f64>,
    pub cells: Vec<Vec<TableCell>>,
    #[serde(default = "standard")]
    pub style: String,
    #[serde(default = "default_text_h")]
    pub text_height: f64,
    /// First row is a title (merged across, larger text).
    #[serde(default)]
    pub title: bool,
    /// The row after the title holds column headers.
    #[serde(default)]
    pub header: bool,
    /// The cell style of each row; missing or empty: by position (Title, Header, Data).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub row_styles: Vec<String>,
    /// Table breaking (TABLEBREAK): the table drawn in several parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaks: Option<crate::TableBreak>,
    /// The CSV file the cells come from (DATALINK).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_link: Option<crate::DataLink>,
    /// What another program's file held for this table beyond the model, kept while the table is
    /// unchanged ([`Table::kept_for`]) so that saving writes it back as read (#4178).
    #[serde(skip)]
    pub kept: Option<std::sync::Arc<KeptTable>>,
    /// Where the rows and columns were when the table was read or made; `None`: where they are
    /// now. Part of the table, so that each copy of it, one in a block editor too, has its own.
    #[serde(skip)]
    pub origin: Option<std::sync::Arc<GridOrigin>>,
}

/// Which row and column of a table each one was before; `None`: put in since. With one row taken
/// out and another put in, their number doesn't say that the ones between have moved.
#[derive(Clone, Debug, PartialEq)]
pub struct GridOrigin {
    pub rows: Vec<Option<usize>>,
    pub columns: Vec<Option<usize>>,
}

/// A table of another program's file as it was read: its own groups and its `*T` display block,
/// with the model they were read into. While the table still equals that model (and sits on the
/// same layer) the writer puts the groups and the block back instead of rebuilding both from the
/// model, which holds only part of what the file has.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptTable {
    /// The table as read (its own `kept` is `None`).
    pub model: Table,
    /// The layer of the table entity when it was read: the block's entities follow it.
    pub layer: String,
    /// The table style the table named, as it was when read (`None`: no such style): the block is
    /// drawn from it, so a style changed since the table was read draws the table afresh.
    pub style: Option<crate::TableStyle>,
    /// The table's groups from its `AcDbTable` subclass on, without extended data. Groups 342 (the
    /// style) and 343 (the block record) hold handles of the file and are written afresh.
    pub groups: Vec<RawTag>,
    /// The entities of the `*T` block, in the block's own coordinates.
    pub block: Vec<crate::Entity>,
    /// Whether the cells were written in the form of DXF 2007 and later (group 301 values).
    pub modern: bool,
    /// Whether the title and header rows come from the table content in the table's extension
    /// dictionary, and the groups alone would give others. A copy of the table has no such
    /// dictionary, so it can't be written from the groups.
    pub rows_in_xdict: bool,
}

/// Tables are equal when their models are and the same rows and columns have moved: `kept` is what
/// the file held beyond the model, so two tables that differ only in it compare equal (undo
/// snapshots and document comparisons see the same table). It is not serialized either.
impl PartialEq for Table {
    fn eq(&self, other: &Self) -> bool {
        let moved = |t: &Table| t.origin.clone().filter(|_| !t.in_place());
        self.same_model(other) && moved(self) == moved(other)
    }
}

impl Table {
    /// Where the rows and columns were, to change it along with them: before they are.
    pub fn origin_mut(&mut self) -> &mut GridOrigin {
        let (rows, columns) = (self.row_heights.len(), self.col_widths.len());
        let whole = || std::sync::Arc::new(GridOrigin { rows: (0..rows).map(Some).collect(), columns: (0..columns).map(Some).collect() });
        std::sync::Arc::make_mut(self.origin.get_or_insert_with(whole))
    }

    /// Whether every row and column is where it was. Some can be missing at the end.
    pub fn in_place(&self) -> bool {
        (0..self.row_heights.len()).all(|r| self.row_in_place(r)) && (0..self.col_widths.len()).all(|c| self.column_in_place(c))
    }

    /// Which row `r` was when the table was read or made; `None`: put in since.
    pub fn row_origin(&self, r: usize) -> Option<usize> {
        self.origin.as_ref().and_then(|o| o.rows.get(r)).map_or(Some(r), |was| *was)
    }

    /// Which column `c` was; `None`: put in since.
    pub fn column_origin(&self, c: usize) -> Option<usize> {
        self.origin.as_ref().and_then(|o| o.columns.get(c)).map_or(Some(c), |was| *was)
    }

    /// Whether row `r` is the one that was there, not one that moved or was put in since.
    pub fn row_in_place(&self, r: usize) -> bool {
        self.row_origin(r) == Some(r)
    }

    /// Whether column `c` is the one that was there.
    pub fn column_in_place(&self, c: usize) -> bool {
        self.column_origin(c) == Some(c)
    }

    /// Whether `self` and `other` agree in everything the model holds (not what was kept).
    pub fn same_model(&self, other: &Table) -> bool {
        self.insert == other.insert
            && self.col_widths == other.col_widths
            && self.row_heights == other.row_heights
            && self.cells == other.cells
            && self.style == other.style
            && self.text_height == other.text_height
            && self.title == other.title
            && self.header == other.header
            && self.row_styles == other.row_styles
            && self.breaks == other.breaks
            && self.data_link == other.data_link
    }

    /// What was kept of this table's file, while the table is unchanged since it was read, with the
    /// rows and columns it had, lies on the layer it was read on and its table style (`style`, the
    /// one the table names) is as it was.
    pub fn kept_for(&self, layer: &str, style: Option<&crate::TableStyle>) -> Option<&KeptTable> {
        self.kept.as_deref().filter(|k| k.layer == layer && k.style.as_ref() == style && self.in_place() && k.model.same_model(self))
    }
}

fn default_text_h() -> f64 {
    0.18
}
