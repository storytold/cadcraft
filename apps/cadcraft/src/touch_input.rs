//! Telling a pen from a finger, for the virtual mouse (`cadcraft_ui_egui::touch`).
//!
//! winit reports a pen on Windows as a touch, with the pointer id as the touch's id; Windows says
//! which device that pointer is. Elsewhere every touch is taken for a finger's.

/// Whether the touch with winit's id `id` is a pen's; `None` when Windows gives no answer.
/// [`GetPointerDevice`] is for a pointer that is an active input, so it may not answer for one that has
/// left.
///
/// winit's touch events don't say which device they are from, and eframe hands them to the app once a
/// frame, so the app asks here then. winit reports the [`WM_POINTERUPDATE`] of a hovering pen as moves.
/// A pen that Windows answers for while it hovers is remembered until it lifts
/// ([`cadcraft_ui_egui::touch::TouchMouse::classify`]).
///
/// The limit of this: a touch with no answer at its start, and not known as a pen's by then, counts as
/// a finger's and acts at the crosshair. That would be so for a pen that came into range, tapped and
/// left between two frames. Whether pens do that is not known: Microsoft's pages promise neither a
/// `WM_POINTERUPDATE` before the touch nor any timing, and it has not been tried with a pen.
///
/// [`GetPointerDevice`]: https://learn.microsoft.com/uwp/api/windows.devices.input.pointerdevice.getpointerdevice
/// [`WM_POINTERUPDATE`]: https://learn.microsoft.com/windows/win32/inputmsg/wm-pointerupdate
#[cfg(target_os = "windows")]
pub fn is_pen(id: u64) -> Option<bool> {
    use windows::Devices::Input::{PointerDevice, PointerDeviceType};
    let device = PointerDevice::GetPointerDevice(u32::try_from(id).ok()?).ok()?;
    Some(device.PointerDeviceType().ok()? == PointerDeviceType::Pen)
}

#[cfg(not(target_os = "windows"))]
pub fn is_pen(_id: u64) -> Option<bool> {
    Some(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_unknown_touch_is_no_pen() {
        assert_ne!(super::is_pen(0), Some(true));
        assert_ne!(super::is_pen(u64::MAX), Some(true));
    }
}
