//! What a scroll over the drawing does, sorted event by event: one frame can hold a wheel's, the
//! fingers' on a trackpad and their momentum's.

use egui::{Event, Modifiers, MouseWheelSource as Source, MouseWheelUnit as Unit, TouchPhase as Phase};

use super::CadApp;

/// How long egui keeps a scroll action without an event, in seconds: its
/// `SCROLL_ACTION_TIMEOUT`, and `RESTING_FINGER_TIMEOUT` for fingers that are still down.
const ACTION_TIMEOUT: f64 = 0.150;
const RESTING_FINGER_TIMEOUT: f64 = 1.0;

/// The scroll noted from the raw wheel events.
#[derive(Default)]
pub(super) struct Scroll {
    action: Option<Action>,
    /// The modifiers the latest finger scroll has met. They hold until the next one starts, so
    /// that letting go of ⇧, resting or the momentum does not change what the fingers do.
    finger_mods: Modifiers,
    /// This frame's finger movement that pans, in points.
    pan: egui::Vec2,
    /// This frame's events that zoom by their own distance: a wheel's, and the fingers' when
    /// Options say so.
    zoom: Vec<Event>,
}

/// egui's running scroll action, which it does not hand out. The modifiers it holds decide whether
/// egui zooms with the scroll, also when the two directions cancel out and its factor stays 1.
#[derive(Clone, Copy)]
struct Action {
    in_touch: bool,
    fingers: bool,
    modifiers: Modifiers,
    last: f64,
}

impl Scroll {
    /// This frame's pan and zoom events. Taken, so that a second pass finds neither.
    pub(super) fn take(&mut self) -> (egui::Vec2, Vec<Event>) {
        (std::mem::take(&mut self.pan), std::mem::take(&mut self.zoom))
    }

    /// Follow egui's scroll action through one wheel event, and return the modifiers it then holds.
    fn follow(&mut self, time: f64, phase: Phase, source: Source, modifiers: Modifiers) -> Modifiers {
        let running = self.action.filter(|a| time - a.last <= if a.in_touch && a.fingers { RESTING_FINGER_TIMEOUT } else { ACTION_TIMEOUT });
        let next = |in_touch, modifiers| Some(Action { in_touch, fingers: source == Source::Trackpad, modifiers, last: time });
        self.action = match phase {
            Phase::Start => next(true, modifiers),
            Phase::Move => match running {
                Some(a) if a.in_touch => next(true, a.modifiers | modifiers),
                _ => next(false, modifiers),
            },
            Phase::End | Phase::Cancel => None,
        };
        self.action.map_or(Modifiers::NONE, |a| a.modifiers)
    }
}

/// Sort the frame's scroll into what pans and what zooms; what egui zooms with is in neither.
/// Called once a frame, also while the drawing is not shown: a scroll that starts then still lets
/// go of the last one's modifiers.
pub(crate) fn note_scroll(app: &mut CadApp, ctx: &egui::Context) {
    let animate = app.shows_animations();
    let fingers_zoom = app.options.trackpad_zooms;
    let opts = ctx.options(|o| o.input_options);
    let scroll = &mut app.canvas.scroll;
    (scroll.pan, scroll.zoom) = (egui::Vec2::ZERO, Vec::new());
    ctx.input(|i| {
        for event in &i.raw.events {
            let Event::MouseWheel { unit, delta, phase, source, modifiers } = event else { continue };
            let held = scroll.follow(i.time, *phase, *source, *modifiers);
            if *source == Source::Trackpad {
                if *phase == Phase::Start {
                    scroll.finger_mods = *modifiers;
                } else {
                    scroll.finger_mods |= *modifiers;
                }
            }
            if *phase != Phase::Move {
                continue;
            }
            // Without animation effects the zoom takes only the events that hold the key
            // themselves (`animation::zoom_delta`).
            let held = if animate { held } else { *modifiers };
            if held.matches_any(opts.zoom_modifier) {
                continue;
            }
            // Only macOS names the source. A wheel there may scroll by points too, when its
            // driver smooths it, so the unit does not tell it from a trackpad (#4220).
            match source {
                Source::Trackpad | Source::Momentum if !fingers_zoom || scroll.finger_mods.shift => {
                    let per = match unit {
                        Unit::Point => 1.0,
                        Unit::Line => opts.line_scroll_speed,
                        Unit::Page => i.viewport_rect().height(),
                    };
                    let d = *delta * per;
                    // egui turns a ⇧ scroll sideways and an ⌥ scroll upright. Where ⇧ is what
                    // makes the fingers pan, they pan both ways.
                    let sideways = held.matches_any(opts.horizontal_scroll_modifier);
                    let upright = held.matches_any(opts.vertical_scroll_modifier);
                    scroll.pan += match (fingers_zoom, sideways, upright) {
                        (false, true, false) => egui::vec2(d.x + d.y, 0.0),
                        (false, false, true) => egui::vec2(0.0, d.x + d.y),
                        _ => d,
                    };
                }
                // The zoom stops with the fingers.
                Source::Momentum => {}
                _ => scroll.zoom.push(event.clone()),
            }
        }
        // With animation effects, egui zooms with all of a frame's scroll when the action the
        // frame ends in holds the key.
        if animate && scroll.action.is_some_and(|a| a.modifiers.matches_any(opts.zoom_modifier)) {
            (scroll.pan, scroll.zoom) = (egui::Vec2::ZERO, Vec::new());
        }
    });
    if !scroll.pan.is_finite() {
        scroll.pan = egui::Vec2::ZERO;
    }
}
