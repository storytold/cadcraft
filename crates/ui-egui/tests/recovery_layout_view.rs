//! Drawing Recovery of a drawing saved on a layout tab: the layout's restored sheet view is kept
//! on the first frame, not replaced by a fit of the extents. SAVEFILEPATH is process-wide, so this
//! has its own test binary.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Layout, Space, Viewport};
use cadcraft_ui_egui::{CadApp, Services};

#[test]
fn recovering_a_layout_drawing_keeps_its_restored_sheet_view() {
    set_io(IoHooks {
        read: |_, _| {
            let mut d = Drawing::new_metric();
            d.layouts = vec![Layout::new("A", 1)].into();
            d.header.set_i64("TILEMODE", 0);
            let vp = Viewport { width: 90.0, height: 60.0, id: 1, ..Viewport::default() };
            d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
            Ok(d)
        },
        write: |_, _| Ok(b"0\nEOF\n".to_vec()),
        plot: None,
    });
    let dir = std::env::temp_dir().join(format!("cadcraft-recovery-layout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Plan.dxf_1-a_3.sv$"), b"0\nEOF\n").unwrap();

    let mut app = CadApp::new(Session::empty(), Services::default());
    app.enable_autosave(&dir);
    assert_eq!(app.recovery.items.len(), 1);
    app.recover_item(0).unwrap();
    assert_eq!(app.session.state().unwrap().space, Space::Paper("A".into()));
    assert!(!app.canvas.zoom_pending, "the first frame must not fit over the restored layout view");
    let _ = std::fs::remove_dir_all(&dir);
}
