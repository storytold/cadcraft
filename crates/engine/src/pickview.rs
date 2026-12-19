//! The view a pick, a selection or an image edge is made through.

use cadcraft_doc::AnnoView;

/// The view a pick is made through: the layers a layout viewport freezes and the annotation
/// scale it draws model space at, so hit geometry is the geometry a drafter sees.
///
/// `Default` is the drawing's own stores: no layer is frozen in a viewport and a top-level
/// annotative object draws at the drawing's own annotation scale (model space at `CANNOSCALE`,
/// paper space at 1:1), as `render::draw::entity_parts` and `cadcraft_doc::entity_bounds` resolve
/// it. From a `&[String]` of frozen layers alone, the annotation context is that default.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PickView<'a> {
    /// The layers frozen in the active layout viewport (`DocState::viewport_frozen`).
    pub frozen: &'a [String],
    /// The annotation scale the view draws top-level annotative objects at
    /// (`DocState::anno_view`).
    pub anno: AnnoView,
}

impl<'a> PickView<'a> {
    /// The drawing's own stores: no viewport.
    pub fn drawing() -> Self {
        Self::default()
    }

    /// A view through the viewport that freezes `frozen`, at its annotation scale.
    pub fn in_viewport(frozen: &'a [String], anno: AnnoView) -> Self {
        PickView { frozen, anno }
    }

    /// The same frozen layers at another annotation scale.
    pub fn with_anno(self, anno: AnnoView) -> Self {
        PickView { anno, ..self }
    }
}

impl<'a> From<&'a [String]> for PickView<'a> {
    fn from(frozen: &'a [String]) -> Self {
        PickView { frozen, anno: AnnoView::Drawing }
    }
}

impl<'a> From<&'a Vec<String>> for PickView<'a> {
    fn from(frozen: &'a Vec<String>) -> Self {
        PickView { frozen, anno: AnnoView::Drawing }
    }
}

impl<'a, const N: usize> From<&'a [String; N]> for PickView<'a> {
    fn from(frozen: &'a [String; N]) -> Self {
        PickView { frozen, anno: AnnoView::Drawing }
    }
}
