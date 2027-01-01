//! Resize edges for the framework's integrated frame ([`crate::title_bar`]: GNOME on Wayland, where the desktop draws
//! no frame). The framework gives the window buttons and the move band, but only a window built from its own shell
//! gets its resize grips; CADCraft hosts its own egui UI, so thin zones along the window's edges start the desktop's
//! resize here. The resize goes through the framework (`WindowAction::StartResize`), which gives the button release
//! back after the desktop's grab.

use craft::ui::runtime::windows::{ResizeEdge, WindowAction, WindowHost};
use craft::window::policy::Frame;
use egui::{Color32, CursorIcon, Pos2, Rect, Sense, Stroke, Vec2, ViewportId};

/// How far into the window an edge resizes it.
const EDGE: f32 = 5.0;
/// How far along an edge a corner reaches, so corners are easy to hit.
const CORNER: f32 = 16.0;

/// The resize zones of a window filling `rect`: edges `edge` deep, and each corner an L of two strips reaching
/// `corner` along both edges (a square would reach into the content).
fn zones(rect: Rect, edge: f32, corner: f32) -> Vec<(ResizeEdge, Rect)> {
    let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    // Never inverted, however small the window.
    let zone = |x0: f32, x1: f32, y0: f32, y1: f32| Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1.max(x0), y1.max(y0)));
    vec![
        (ResizeEdge::TopLeft, zone(l, l + corner, t, t + edge)),
        (ResizeEdge::TopLeft, zone(l, l + edge, t + edge, t + corner)),
        (ResizeEdge::TopRight, zone(r - corner, r, t, t + edge)),
        (ResizeEdge::TopRight, zone(r - edge, r, t + edge, t + corner)),
        (ResizeEdge::BottomLeft, zone(l, l + corner, b - edge, b)),
        (ResizeEdge::BottomLeft, zone(l, l + edge, b - corner, b - edge)),
        (ResizeEdge::BottomRight, zone(r - corner, r, b - edge, b)),
        (ResizeEdge::BottomRight, zone(r - edge, r, b - corner, b - edge)),
        (ResizeEdge::Top, zone(l + corner, r - corner, t, t + edge)),
        (ResizeEdge::Bottom, zone(l + corner, r - corner, b - edge, b)),
        (ResizeEdge::Left, zone(l, l + edge, t + corner, b - corner)),
        (ResizeEdge::Right, zone(r - edge, r, t + corner, b - corner)),
    ]
}

fn cursor(edge: ResizeEdge) -> CursorIcon {
    match edge {
        ResizeEdge::Top => CursorIcon::ResizeNorth,
        ResizeEdge::Bottom => CursorIcon::ResizeSouth,
        ResizeEdge::Right => CursorIcon::ResizeEast,
        ResizeEdge::Left => CursorIcon::ResizeWest,
        ResizeEdge::TopRight => CursorIcon::ResizeNorthEast,
        ResizeEdge::BottomRight => CursorIcon::ResizeSouthEast,
        ResizeEdge::TopLeft => CursorIcon::ResizeNorthWest,
        ResizeEdge::BottomLeft => CursorIcon::ResizeSouthWest,
        _ => CursorIcon::Default,
    }
}

/// Resize zones along the root window's edges and a hairline border, while the framework's integrated frame is the
/// window's and the window is neither maximized nor full screen. The zones sit above everything else (in the
/// foreground order), so a press there resizes instead of reaching the panel or canvas under it.
pub(crate) fn show(ctx: &egui::Context) {
    let host = WindowHost::of(ctx);
    if !matches!(host.frame(), Frame::Integrated(_)) {
        return;
    }
    let (maximized, fullscreen) = ctx.input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false)));
    if maximized || fullscreen {
        return;
    }
    let screen = ctx.content_rect();
    let dark = crate::theme::active() == egui::Theme::Dark;
    egui::Area::new(egui::Id::unique("cadcraft_window_edges")).order(egui::Order::Foreground).fixed_pos(screen.min).interactable(true).show(
        ctx,
        |ui| {
            ui.set_min_size(Vec2::ZERO);
            for (n, (edge, rect)) in zones(screen, EDGE, CORNER).into_iter().enumerate() {
                if rect.width() <= 0.0 || rect.height() <= 0.0 {
                    continue;
                }
                let response = ui.interact(rect, ui.scope_id().with(("edge", n)), Sense::drag()).on_hover_cursor(cursor(edge));
                // Sensing only drags, a drag starts on the press itself.
                if response.drag_started() {
                    host.act(ViewportId::ROOT, WindowAction::StartResize(edge));
                }
            }
            // Without the desktop's frame or shadow, a hairline keeps the window apart from what's behind it.
            ui.painter().rect_stroke(screen, 0.0, Stroke::new(1.0, Color32::from_black_alpha(if dark { 160 } else { 60 })), egui::StrokeKind::Inside);
        },
    );
}

#[cfg(test)]
mod tests {
    use super::{ResizeEdge, zones};
    use egui::{Pos2, Rect};

    #[test]
    fn resize_zones_line_the_edges_without_overlapping() {
        let window = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let zones = zones(window, 5.0, 16.0);
        let at = |x: f32, y: f32| zones.iter().filter(|(_, r)| r.contains(Pos2::new(x, y))).map(|(e, _)| *e).collect::<Vec<_>>();
        assert_eq!(at(1.0, 1.0), [ResizeEdge::TopLeft]);
        assert_eq!(at(2.0, 12.0), [ResizeEdge::TopLeft]);
        assert_eq!(at(400.0, 2.0), [ResizeEdge::Top]);
        assert_eq!(at(799.0, 300.0), [ResizeEdge::Right]);
        assert_eq!(at(400.0, 599.0), [ResizeEdge::Bottom]);
        assert_eq!(at(1.0, 300.0), [ResizeEdge::Left]);
        assert_eq!(at(799.0, 599.0), [ResizeEdge::BottomRight]);
        assert!(at(400.0, 300.0).is_empty(), "the middle of the window is left alone");
        assert!(at(12.0, 12.0).is_empty(), "corners stay along the edges");
        // Strips meet without overlapping.
        for y in [0.5, 4.5, 5.5, 15.5, 16.5, 595.5] {
            for x in [0.5, 4.5, 5.5, 15.5, 16.5, 795.5, 799.5] {
                assert!(at(x, y).len() <= 1, "({x}, {y}): {:?}", at(x, y));
            }
        }
        // A window smaller than its corners gets empty (not inverted) edge zones.
        for (_, r) in super::zones(Rect::from_min_size(Pos2::ZERO, egui::vec2(20.0, 20.0)), 5.0, 16.0) {
            assert!(r.width() >= 0.0 && r.height() >= 0.0);
        }
    }
}
