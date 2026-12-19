//! Drawing Recovery of a drawing saved on a layout tab: the layout's sheet view read from the file
//! is kept on the first frame, not replaced by a fit of the extents; a layout with no sheet view
//! is fitted on the first frame, when the canvas size is known. SAVEFILEPATH is process-wide, so
//! this has its own test binary.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Layout, Space, Viewport};
use cadcraft_ui_egui::{CadApp, Services};

#[test]
fn recovering_a_layout_drawing_keeps_a_read_sheet_view_and_fits_a_derived_one() {
    set_io(IoHooks {
        read: |bytes, _| {
            let mut d = Drawing::new_metric();
            d.layouts = vec![Layout::new("A", 1)].into();
            d.header.set_i64("TILEMODE", 0);
            if bytes.starts_with(b"sheet") {
                let vp = Viewport { width: 90.0, height: 60.0, id: 1, ..Viewport::default() };
                d.add(&Space::Paper("A".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
            }
            Ok(d)
        },
        write: |_, _| Ok(b"0\nEOF\n".to_vec()),
        plot: None,
    });
    let dir = std::env::temp_dir().join(format!("cadcraft-recovery-layout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Sheet.dxf_1-a_3.sv$"), b"sheet\nEOF\n").unwrap();
    std::fs::write(dir.join("Plain.dxf_1-a_4.sv$"), b"plain\nEOF\n").unwrap();

    let mut app = CadApp::new(Session::empty(), Services::default());
    app.enable_autosave(&dir);
    assert_eq!(app.recovery.items.len(), 2);
    for (name, zoom) in [("Sheet.dxf", false), ("Plain.dxf", true)] {
        let i = app.recovery.items.iter().position(|r| r.drawing == name).unwrap();
        app.recover_item(i).unwrap();
        assert_eq!(app.session.state().unwrap().space, Space::Paper("A".into()));
        assert_eq!(app.canvas.zoom_pending, zoom, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
