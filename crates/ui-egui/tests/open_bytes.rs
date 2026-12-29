//! Opening a drawing from its contents, where the file has no path (the web's File > Open… picker
//! and files dropped on the page, #55).

use cadcraft_engine::Session;
use cadcraft_engine::cmd::exchange::set_pdf_import;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Line, Space};
use cadcraft_engine::geom::Vec3;
use cadcraft_ui_egui::{CadApp, Services};

#[test]
fn open_bytes_opens_the_named_drawing_and_reports_failures() {
    // A reader that only accepts what a DXF starts with: proves the bytes arrive unchanged.
    set_io(IoHooks {
        read: |b, _| if b.starts_with(b"0\nSECTION\n") { Ok(Drawing::new_imperial()) } else { Err("not a drawing".into()) },
        write: |_, _| Ok(Vec::new()),
        plot: None,
    });
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.ui.start_tab = true;

    app.open_bytes("Bracket.dwg", b"0\nSECTION\n2\nHEADER\n");
    assert_eq!(app.session.docs.len(), 1);
    assert_eq!(app.session.state().map(|s| s.title.clone()).ok().as_deref(), Some("Bracket.dwg"));
    assert!(!app.ui.start_tab && app.session.state().unwrap().first_frame_fit_pending(), "shown and zoomed like a drawing opened from a path");

    // A file the reader rejects: nothing opens; the error reaches the command line and status bar.
    app.open_bytes("junk.dxf", b"junk");
    assert_eq!(app.session.docs.len(), 1);
    assert!(app.session.log.last().is_some_and(|l| l.contains("not a drawing")), "{:?}", app.session.log.last());
    assert!(app.status.as_ref().is_some_and(|(s, _)| s.contains("not a drawing")));

    // Too large to hold in memory: refused before anything is read, with the limit named.
    assert!(CadApp::open_size_error("big.dwg", CadApp::MAX_OPEN_BYTES).is_none());
    let e = CadApp::open_size_error("huge.dwg", CadApp::MAX_OPEN_BYTES * 2);
    assert_eq!(e.as_deref(), Some("Open: huge.dwg is 512.0 MB, larger than the 256 MB CADCraft opens in the browser"));
    app.open_failed(e.unwrap_or_default());
    assert_eq!(app.session.log.last().map(String::as_str), Some("Open: huge.dwg is 512.0 MB, larger than the 256 MB CADCraft opens in the browser"));
    assert_eq!(app.session.docs.len(), 1);
}

/// A shell driven from outside -- the web build in a page that sent the drawing -- reports a
/// failed open to whoever sent it (#1603); the status bar and command line are no use to them.
/// The error is readable once, so one failed open is reported once.
#[test]
fn a_failed_open_is_reported_once() {
    set_io(IoHooks {
        read: |b, _| if b.starts_with(b"0\nSECTION\n") { Ok(Drawing::new_imperial()) } else { Err("not a drawing".into()) },
        write: |_, _| Ok(Vec::new()),
        plot: None,
    });
    let mut app = CadApp::new(Session::empty(), Services::default());
    assert_eq!(app.take_open_error(), None, "nothing has been opened yet");

    app.open_bytes("junk.dxf", b"junk");
    assert!(app.take_open_error().is_some_and(|e| e.contains("not a drawing")));
    assert_eq!(app.take_open_error(), None, "reported once, not on every frame after");

    // Refused before anything is read: also reported.
    app.open_failed("Open: huge.dwg is too large");
    assert_eq!(app.take_open_error().as_deref(), Some("Open: huge.dwg is too large"));

    // A drawing that opens leaves nothing to report.
    app.open_bytes("Bracket.dxf", b"0\nSECTION\n2\nHEADER\n");
    assert_eq!(app.session.docs.len(), 1);
    assert_eq!(app.take_open_error(), None);
}

/// eliets2's case on #1627: a failure nobody read yet, then a drawing that opens. The later open
/// is the result: the shell must not report the earlier failure as if this open had failed. (The
/// web shell reads the error after every file, so it posts the failure before the next file
/// opens; see `report_open_error` in apps/cadcraft-web.)
#[test]
fn a_drawing_that_opens_clears_an_unread_failure() {
    set_io(IoHooks {
        read: |b, _| if b.starts_with(b"0\nSECTION\n") { Ok(Drawing::new_imperial()) } else { Err("not a drawing".into()) },
        write: |_, _| Ok(Vec::new()),
        plot: None,
    });
    let mut app = CadApp::new(Session::empty(), Services::default());

    app.open_bytes("junk.dxf", b"junk");
    app.open_bytes("Bracket.dxf", b"0\nSECTION\n2\nHEADER\n");
    assert_eq!(app.session.docs.len(), 1);
    assert_eq!(app.take_open_error(), None, "the latest open succeeded");

    // Refused before it was read, then a drawing that opens: cleared too.
    app.open_failed("Open: huge.dwg is too large");
    app.open_bytes("Plate.dxf", b"0\nSECTION\n2\nHEADER\n");
    assert_eq!(app.take_open_error(), None);

    // And a failure after a success is still reported, once.
    app.open_bytes("junk2.dxf", b"junk");
    assert!(app.take_open_error().is_some_and(|e| e.contains("not a drawing")));
    assert_eq!(app.take_open_error(), None);
}

/// The desktop build reads a drawing on a worker thread (`opening`) and finishes the open on a
/// later frame: a read that fails there is recorded like a failed open from bytes, once.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_background_open_that_fails_is_recorded_once() {
    let mut app = CadApp::new(Session::empty(), Services::default());
    let missing = std::env::temp_dir().join(format!("cadcraft-open-error-{}-missing.dxf", std::process::id()));
    assert!(!missing.exists());

    app.open_path(&missing);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.opening.busy() {
        app.finish_opening();
        assert!(std::time::Instant::now() < deadline, "background OPEN did not finish");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(app.session.docs.is_empty());
    assert!(app.take_open_error().is_some(), "the failed read is recorded");
    assert_eq!(app.take_open_error(), None, "and read once");
}

/// A drawing the page embedding the app sent has a file there: Save writes it again, without the
/// file dialog a drawing with no file gets (#2292).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn save_writes_a_host_drawing_under_the_name_it_came_with() {
    set_io(IoHooks {
        read: |b, _| if b.starts_with(b"0\nSECTION\n") { Ok(Drawing::new_imperial()) } else { Err("not a drawing".into()) },
        write: |_, _| Ok(Vec::new()),
        plot: None,
    });
    let dir = std::env::temp_dir().join(format!("cadcraft-host-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Plan.dxf");
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = asked.clone();
    let pick = move |_: &str| {
        count.set(count.get() + 1);
        None
    };
    let mut app = CadApp::new(Session::empty(), Services { pick_save: Some(Box::new(pick)), ..Services::default() });

    app.open_host_bytes(&file.to_string_lossy(), b"0\nSECTION\n2\nHEADER\n");
    app.run("qsave", serde_json::Value::Null).unwrap();
    let written = file.exists();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(written, "saved under the name it came with");
    assert_eq!(asked.get(), 0);

    // A PDF is imported, whatever its name: Save must not write a drawing over it.
    set_pdf_import(|_, _| {
        let mut d = Drawing::new_metric();
        let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) });
        d.add(&Space::Model, Common::default(), line).map_err(|e| e.to_string())?;
        Ok((d, 1))
    });
    app.open_host_bytes("sheet.dxf", b"%PDF-1.7\n");
    assert_eq!(app.session.docs.len(), 2);
    assert_eq!(app.session.state().unwrap().path, None);

    // One picked or dropped in the app has no file there: Save asks for a name.
    app.open_bytes("Picked.dxf", b"0\nSECTION\n2\nHEADER\n");
    app.run("qsave", serde_json::Value::Null).unwrap();
    assert_eq!(asked.get(), 1);
}
