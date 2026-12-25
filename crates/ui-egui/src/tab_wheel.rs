//! The mouse wheel over a tab bar steps to the tab before or after the current one (#4207).

use egui::{Event, MouseWheelSource, MouseWheelUnit, Rect, TouchPhase};

/// The tab to go to from tab `current` of `count` when the wheel turned over `bar`: up for the one
/// before, down for the one after, a tab a notch, stopping at the ends. None when it stays, as
/// while a menu or a list is open, which a click would close first.
pub(crate) fn turned_to(ui: &egui::Ui, bar: Rect, current: usize, count: usize) -> Option<usize> {
    let busy = !ui.is_enabled() || egui::Popup::is_any_open(ui.ctx()) || ui.input(|i| i.pointer.any_down());
    if busy || !ui.rect_contains_pointer(bar) {
        return None;
    }
    let turned: f32 = ui.input(|i| i.raw.events.iter().map(notches).sum());
    if turned == 0.0 {
        return None;
    }
    // A finely stepped wheel sends parts of a notch: what doesn't make a whole one is kept, until
    // the wheel turns back.
    let id = ui.scope_id().with("tab_wheel");
    let kept = ui.data(|d| d.get_temp::<f32>(id)).filter(|k| k * turned > 0.0).unwrap_or(0.0);
    let steps = (kept + turned).trunc();
    ui.data_mut(|d| d.insert_temp(id, kept + turned - steps));
    let to = current.saturating_add_signed(-steps as isize).min(count.checked_sub(1)?);
    (to != current).then_some(to)
}

/// How many notches up a wheel event is, one at most. Scrolling in points comes from a trackpad or
/// a touch screen, which would run on through the tabs after the fingers left: it counts as none,
/// and so does a turn with a key held, which zooms or scrolls sideways elsewhere.
fn notches(event: &Event) -> f32 {
    let Event::MouseWheel { unit, delta, phase: TouchPhase::Move, source, modifiers } = event else { return 0.0 };
    match (unit, source) {
        _ if modifiers.any() || !delta.y.is_finite() || delta.y == 0.0 => 0.0,
        (MouseWheelUnit::Point, _) => 0.0,
        // macOS speeds the wheel up: a notch can be a part of a line or many of them.
        (_, MouseWheelSource::Wheel) => delta.y.signum(),
        _ => delta.y.clamp(-1.0, 1.0),
    }
}
