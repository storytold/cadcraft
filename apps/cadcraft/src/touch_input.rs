//! Telling a pen from a finger, for the virtual mouse (`cadcraft_ui_egui::touch`).
//!
//! winit reports a pen on Windows as a touch, with the pointer id as the touch's id; Windows says
//! which device that pointer is. Elsewhere winit reports a pen as a mouse, so a touch is a finger.

/// Whether the touch with winit's id `id` is a pen's; `None` when Windows does not know the pointer,
/// as after it has left. Windows knows a pen for as long as it is in range, so also while it hovers
/// before and after a touch.
///
/// The limit of this: winit's touch events don't say which device they are from, so the app asks here
/// once a frame, about the events the frame brings. A pen that comes into range, taps and leaves
/// again between two frames is unknown by then and counts as a finger, so that tap acts at the
/// crosshair instead of at the pen's tip. A pen seen hovering in an earlier frame is remembered until
/// it lifts ([`cadcraft_ui_egui::touch::TouchMouse::classify`]), then has to be seen again.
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
