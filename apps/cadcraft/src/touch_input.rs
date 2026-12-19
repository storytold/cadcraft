//! Telling a pen from a finger, for the virtual mouse (`cadcraft_ui_egui::touch`).
//!
//! winit reports a pen on Windows as a touch, with the pointer id as the touch's id; Windows says
//! which device that pointer is. Elsewhere winit reports a pen as a mouse, so a touch is a finger.

/// Whether the touch with winit's id `id` is a pen's. Windows knows a pen for as long as it is in
/// range, so also while it hovers before and after a touch; one it no longer knows counts as a
/// finger.
#[cfg(target_os = "windows")]
pub fn is_pen(id: u64) -> bool {
    use windows::Devices::Input::{PointerDevice, PointerDeviceType};
    u32::try_from(id).is_ok_and(|id| {
        let device = PointerDevice::GetPointerDevice(id).and_then(|device| device.PointerDeviceType());
        device.is_ok_and(|kind| kind == PointerDeviceType::Pen)
    })
}

#[cfg(not(target_os = "windows"))]
pub fn is_pen(_id: u64) -> bool {
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_unknown_touch_is_a_finger() {
        assert!(!super::is_pen(0));
        assert!(!super::is_pen(u64::MAX));
    }
}
