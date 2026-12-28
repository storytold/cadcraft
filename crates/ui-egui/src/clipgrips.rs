//! The invert arrow on a selected clipped block or xref reference: an arrow on the boundary's
//! first edge, as the clip boundary's own grips do for the vertices (those are ordinary grips,
//! see `cadcraft_engine::grips`). A click flips the clip between keeping what is inside the
//! boundary and what is outside, by running `xclip` with the `invert` option (one undo step).
//! The arrow points to the side the clip hides now.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, vec2};
use serde_json::json;

use crate::CadApp;
use crate::canvas::Xf;
use crate::theme::Tokens;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::grips::{ClipArrow, clip_arrow};

/// Most selected references whose arrow is shown (as for the other grips).
const MAX_REFERENCES: usize = 200;

/// The arrows of the selected clipped references that are shown and not on a locked layer.
pub(crate) fn of_selection(app: &CadApp) -> Vec<(Handle, ClipArrow)> {
    let sel = app.session.selection();
    if !app.session.shows_grips(sel.len()) {
        return Vec::new();
    }
    let Ok(st) = app.session.state() else { return Vec::new() };
    sel.iter()
        .take(MAX_REFERENCES)
        .filter_map(|h| {
            let e = st.doc.entity(*h).filter(|e| matches!(e.kind, EntityKind::Insert(_)))?;
            if !st.shows(e) || st.doc.layer(&e.common.layer).is_some_and(|l| l.locked) {
                return None;
            }
            clip_arrow(&st.doc, e).map(|a| (*h, a))
        })
        .collect()
}

/// The screen outline of the arrow (size `gs`, half the side of a square grip): a block arrow
/// across the boundary, like the dynamic block flip arrow.
fn outline(xf: &Xf, a: &ClipArrow, gs: f32) -> [Pos2; 7] {
    let c = xf.to_screen(a.at);
    let ahead = xf.to_screen(a.at + a.out) - c;
    let mut u = if ahead.length() > 1e-6 { ahead / ahead.length() } else { vec2(0.0, -1.0) };
    if a.inverted {
        u = -u;
    }
    let n = vec2(-u.y, u.x);
    let (tail, neck, tip, shaft, head) = (gs * 1.4, gs * 0.2, gs * 1.4, gs * 0.5, gs * 1.4);
    [
        c - u * tail + n * shaft,
        c - u * neck + n * shaft,
        c - u * neck + n * head,
        c + u * tip,
        c - u * neck - n * head,
        c - u * neck - n * shaft,
        c - u * tail - n * shaft,
    ]
}

/// Whether `p` is on the arrow (its box, a little larger, as for other grips).
fn hit(xf: &Xf, a: &ClipArrow, gs: f32, p: Pos2) -> bool {
    Rect::from_points(&outline(xf, a, gs)).expand(3.0).contains(p)
}

/// Draw the arrows of the selection; the one under the cursor warm.
pub(crate) fn draw(app: &CadApp, painter: &Painter, xf: &Xf, rect: Rect, hover: Option<Pos2>) {
    let t = Tokens::get();
    let gs = app.session.settings.gripsize as f32;
    for (_, a) in of_selection(app) {
        if !rect.contains(xf.to_screen(a.at)) {
            continue;
        }
        let pts = outline(xf, &a, gs);
        let fill = if hover.is_some_and(|p| hit(xf, &a, gs, p)) { Color32::from_rgb(0xff, 0x7f, 0x9f) } else { t.grip };
        let stroke = Stroke::new(1.0, Color32::from_rgb(0x10, 0x30, 0x80));
        // The arrow isn't convex: its shaft and head are filled apart, then outlined.
        let [t0, n0, h0, tip, h1, n1, t1] = pts;
        painter.add(Shape::convex_polygon(vec![t0, n0, n1, t1], fill, Stroke::NONE));
        painter.add(Shape::convex_polygon(vec![h0, tip, h1], fill, Stroke::NONE));
        painter.add(Shape::closed_line(pts.to_vec(), stroke));
    }
}

/// The reference whose invert arrow is under `hover`, if any.
pub(crate) fn at(app: &CadApp, xf: &Xf, hover: Option<Pos2>) -> Option<Handle> {
    // The 3D view shows no grips.
    let p = hover.filter(|_| !crate::canvas::showing_3d(app))?;
    let gs = app.session.settings.gripsize as f32;
    // An arrow whose centre is off the canvas is not drawn, so it takes no click either.
    of_selection(app).into_iter().find(|(_, a)| xf.rect.contains(xf.to_screen(a.at)) && hit(xf, a, gs, p)).map(|(h, _)| h)
}

/// A click on the invert arrow of reference `h`.
pub(crate) fn click(app: &mut CadApp, h: Handle) {
    if let Err(e) = app.run("xclip", json!({ "handle": h.hex(), "option": "invert" })) {
        app.session.echo(e);
    }
}

#[cfg(test)]
mod tests {
    use cadcraft_engine::Session;
    use cadcraft_engine::doc::{Common, EntityKind, Handle, Insert, Space};
    use cadcraft_engine::geom::Vec3;
    use serde_json::json;

    use super::{at, click, of_selection, outline};
    use crate::canvas::Xf;
    use crate::{CadApp, Services};

    /// An app with block B and a reference to it at the origin clipped to (20,-10)-(70,10).
    fn clipped() -> (CadApp, Handle) {
        let mut s = Session::new();
        let r = s.execute("line", &json!({ "points": [[0, 0], [100, 0]] })).unwrap();
        let a = r.get("handle").unwrap_or(&r["handles"][0]).as_str().unwrap().to_string();
        s.execute("block", &json!({ "name": "B", "base": [0, 0], "handles": [a], "keep": "delete" })).unwrap();
        let kind = EntityKind::Insert(Insert { block: "B".into(), insert: Vec3::ZERO, ..Insert::default() });
        let h = s.doc_mut().unwrap().add(&Space::Model, Common::default(), kind).unwrap();
        s.execute("xclip", &json!({ "handle": h.hex(), "rectangle": [[20, -10], [70, 10]] })).unwrap();
        (CadApp::new(s, Services::default()), h)
    }

    fn view(app: &CadApp) -> Xf {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let at = cadcraft_engine::geom::Vec2::new(45.0, 0.0);
        let _ = app;
        Xf { rect, center: at, scale: 4.0, twist: 0.0 }
    }

    fn inverted(app: &CadApp, h: Handle) -> bool {
        matches!(&app.session.doc().unwrap().entity(h).unwrap().kind, EntityKind::Insert(i) if i.clip.as_ref().is_some_and(|c| c.inverted))
    }

    /// Only a selected clipped reference shows the arrow.
    #[test]
    fn the_arrow_shows_on_a_selected_clipped_reference_only() {
        let (mut app, h) = clipped();
        assert!(of_selection(&app).is_empty(), "not selected");
        app.session.set_selection(vec![h]);
        assert_eq!(of_selection(&app).len(), 1);
        app.session.execute("xclip", &json!({ "handle": h.hex(), "option": "delete" })).unwrap();
        assert!(of_selection(&app).is_empty(), "no clip: no arrow");
    }

    /// A reference on a locked layer, or hidden, shows no arrow.
    #[test]
    fn a_locked_or_hidden_reference_has_no_arrow() {
        let (mut app, h) = clipped();
        app.session.set_selection(vec![h]);
        assert_eq!(of_selection(&app).len(), 1);
        app.session.execute("layer.set", &json!({ "name": "0", "locked": true })).unwrap();
        assert!(of_selection(&app).is_empty(), "locked layer");
        app.session.execute("layer.set", &json!({ "name": "0", "locked": false })).unwrap();
        assert_eq!(of_selection(&app).len(), 1);
        app.run("hideobjects", json!({ "handles": [h.hex()] })).unwrap();
        app.session.set_selection(vec![h]);
        assert!(of_selection(&app).is_empty(), "hidden");
    }

    /// The arrow is hit where it is drawn and a click on it flips the clip, once, undoably.
    #[test]
    fn a_click_on_the_arrow_inverts_the_clip() {
        let (mut app, h) = clipped();
        app.session.set_selection(vec![h]);
        let xf = view(&app);
        let (_, a) = of_selection(&app).remove(0);
        let c = xf.to_screen(a.at);
        assert_eq!(at(&app, &xf, Some(c)), Some(h));
        assert_eq!(at(&app, &xf, Some(c + egui::vec2(0.0, 80.0))), None, "far from the arrow");
        click(&mut app, h);
        assert!(inverted(&app, h));
        app.session.undo().unwrap();
        assert!(!inverted(&app, h));
    }

    /// `draw` leaves out an arrow whose centre is off the canvas; its box then takes no click.
    #[test]
    fn an_arrow_that_is_not_drawn_takes_no_click() {
        let (mut app, h) = clipped();
        app.session.set_selection(vec![h]);
        let (_, a) = of_selection(&app).remove(0);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        // The arrow's centre one pixel left of the canvas, its box reaching into it.
        let off = Xf { rect, center: cadcraft_engine::geom::Vec2::new(45.0 + 401.0 / 4.0, 0.0), scale: 4.0, twist: 0.0 };
        let c = off.to_screen(a.at);
        assert!(c.x < 0.0 && c.x > -2.0, "{c:?}");
        assert_eq!(at(&app, &off, Some(egui::pos2(1.0, c.y))), None);
        let on = view(&app);
        assert_eq!(at(&app, &on, Some(on.to_screen(a.at))), Some(h));
    }

    /// With XCLIPFRAME 0 the boundary is not shown: no arrow is drawn, and none takes a click.
    #[test]
    fn no_arrow_is_drawn_or_hit_with_the_frame_hidden() {
        let (mut app, h) = clipped();
        app.session.set_selection(vec![h]);
        let xf = view(&app);
        let (_, a) = of_selection(&app).remove(0);
        let c = xf.to_screen(a.at);
        assert_eq!(at(&app, &xf, Some(c)), Some(h));
        app.session.execute("xclipframe", &json!({ "value": 0 })).unwrap();
        assert!(of_selection(&app).is_empty());
        assert_eq!(at(&app, &xf, Some(c)), None);
        app.session.execute("xclipframe", &json!({ "value": 1 })).unwrap();
        assert_eq!(at(&app, &xf, Some(c)), Some(h));
    }

    /// The arrow points out of the boundary while the clip keeps the inside, and turns round once
    /// the clip is inverted.
    #[test]
    fn the_arrow_points_to_the_hidden_side() {
        let (mut app, h) = clipped();
        app.session.set_selection(vec![h]);
        let xf = view(&app);
        let tip_y = |app: &CadApp| {
            let (_, a) = of_selection(app).remove(0);
            outline(&xf, &a, 4.0)[3].y - xf.to_screen(a.at).y
        };
        // The first edge is the bottom one: outside is down the drawing, down the screen is +y.
        assert!(tip_y(&app) > 0.0);
        click(&mut app, h);
        assert!(tip_y(&app) < 0.0);
    }
}
