use super::{Bounds2, Result, Session, Space, Vec2, View};
use crate::view::{Refused, with_margin};

impl Session {
    // ---------------- views ----------------

    /// The limits of the space being edited: the sheet in paper space, else LIMMIN/LIMMAX.
    pub fn zoom_limits(&self) -> Result<Bounds2> {
        let d = self.doc()?;
        if let Space::Paper(name) = self.space()
            && let Some(sheet) = cadcraft_render::sheet(d, &name)
        {
            return Ok(sheet.bounds());
        }
        let lo = d.header.point("LIMMIN").map(|p| p.xy()).unwrap_or(Vec2::ZERO);
        let hi = d.header.point("LIMMAX").map(|p| p.xy()).unwrap_or(Vec2::new(12.0, 9.0));
        Ok(Bounds2::new(lo, hi))
    }

    /// Fit the view to the extents of the space being edited (its limits when it is empty), 5%
    /// to spare (none when that alone would overflow the height). A refused fit keeps the view,
    /// says why on the command line and returns that message.
    pub fn zoom_extents(&mut self) -> Result<Option<&'static str>> {
        // Live navigation, not a command: a routine that owns the drawing must not have the
        // viewport's stored view written under it by a double middle-click or a drawing opened
        // from outside, as that write would join the routine's undo step ([`Session::lisp_owns_view`]).
        if self.lisp_owns_view() {
            return Ok(None);
        }
        let space = self.space();
        let ext = self.doc()?.extents(&space);
        let (w, h) = self.viewport_px;
        let ext = if ext.is_empty() { self.zoom_limits()? } else { ext };
        let st = self.state_mut()?;
        let aspect = st.zoom_aspect(w / h.max(1.0));
        let twist = st.zoom_frame().twist;
        // As ZOOM's other fits: extents a view can't hold keep the view, and say so (#3812).
        let refused = match View::twisted_box_whole(ext, twist) {
            None => Some(Refused::TooLarge),
            Some((center, bw, bh)) => {
                let height = with_margin(bh.max(bw / aspect.max(1e-6)).max(1e-6), 1.05);
                st.try_zoom_frame(View { center, height, twist }).err()
            }
        };
        let said = refused.map(Refused::zoom_message);
        if let Some(m) = said {
            self.echo(m);
        }
        Ok(said)
    }

    /// The tallest view `zoom_about` keeps: it clamps to this, so a fit taller than this is cut
    /// down by it.
    pub(crate) const MAX_ZOOM_HEIGHT: f64 = 1e12;

    /// Zoom by `factor` (> 1 zooms in) keeping `about` fixed on screen.
    pub fn zoom_about(&mut self, factor: f64, about: Vec2) -> Result<()> {
        if !(factor.is_finite() && factor > 0.0) {
            return Ok(());
        }
        // The wheel and a pinch are live navigation: they leave the viewport's stored view alone
        // while a routine owns the drawing ([`Session::lisp_owns_view`]). The session's own view
        // still moves, so model space, paper space and a locked viewport keep zooming.
        if self.lisp_owns_view() {
            return Ok(());
        }
        let st = self.state_mut()?;
        let v = st.view();
        let h = (v.height / factor).clamp(1e-9, Self::MAX_ZOOM_HEIGHT);
        let k = h / v.height;
        let c = about + (v.center - about) * k;
        st.set_view_quiet(View { center: c, height: h, twist: v.twist });
        Ok(())
    }
}
