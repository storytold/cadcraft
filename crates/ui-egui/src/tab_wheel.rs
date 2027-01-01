//! The mouse wheel over a tab bar steps to the tab before or after the current one (#4207).

use std::ops::RangeInclusive;

use egui::{Event, MouseWheelSource, MouseWheelUnit, Rect, TouchPhase};

/// The tab to go to from tab `current` of `count` when the wheel turned over `bar`: up for the one
/// before, down for the one after, a tab a notch, stopping at the ends. None when it stays, as
/// while a menu or a list is open, which a click would close first.
pub(crate) fn turned_to(ui: &egui::Ui, bar: Rect, current: usize, count: usize) -> Option<usize> {
    let (at, last) = (current as isize, count.checked_sub(1)? as isize);
    let by = turned_by(ui, bar, -at..=last - at);
    (by != 0).then(|| current.saturating_add_signed(by))
}

/// How many tabs to go on when the wheel turned over `bar`: below 0 for back, 0 to stay. The count
/// is kept in `range`, which holds 0, at every notch.
pub(crate) fn turned_by(ui: &egui::Ui, bar: Rect, range: RangeInclusive<isize>) -> isize {
    let (first, last) = range.into_inner();
    let id = ui.scope_id().with("tab_wheel");
    // A finely stepped wheel sends parts of a notch: what doesn't make a whole one is kept, until
    // the wheel turns back or the pointer leaves. `held` is a turn counted but not made yet.
    let (mut kept, held) = ui.data(|d| d.get_temp::<(f32, Option<isize>)>(id)).unwrap_or_default();
    let mut by = held.unwrap_or(0).clamp(first, last);
    let clicking = ui.input(|i| i.pointer.any_down() || i.pointer.any_pressed() || i.pointer.any_released());
    let blocked =
        clicking || !ui.is_enabled() || egui::Popup::is_any_open(ui.ctx()) || !craft::ui::runtime::overlay::open_popups(ui.ctx()).is_empty();
    if blocked || !ui.rect_contains_pointer(bar) {
        ui.data_mut(|d| d.remove::<(f32, Option<isize>)>(id));
        return if blocked { 0 } else { by };
    }
    for turn in ui.input(|i| i.raw.events.iter().map(notches).filter(|n| *n != 0.0).collect::<Vec<_>>()) {
        if kept * turn < 0.0 {
            kept = 0.0;
        }
        let steps = (kept + turn).trunc();
        kept += turn - steps;
        by = by.saturating_sub(steps as isize).clamp(first, last);
    }
    // A text field applies what was typed in it when it loses the keyboard, which a click on a tab
    // takes away. The wheel does the same, and turns the tab a frame later, once the field is done.
    let hold = by != 0 && held.is_none() && ui.ctx().text_edit_focused();
    if hold {
        ui.memory_mut(|m| m.focused().into_iter().for_each(|field| m.surrender_focus(field)));
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(id, (kept, hold.then_some(by))));
    if hold { 0 } else { by }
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
