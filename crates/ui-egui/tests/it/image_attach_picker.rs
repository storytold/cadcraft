//! IMAGEATTACH from the Insert menu or typed (#1702): the host's image picker asks for the file,
//! then the command line asks where to put it. Cancelling the picker attaches nothing, and JSON
//! calls never open it.

use super::pdf_import_dialog::{drop_files, drop_harness};
use super::workspace_focus::{drawing, focused, steps, tap};
use std::cell::Cell;
use std::rc::Rc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::set_image_decoder;
use cadcraft_engine::doc::{EntityKind, Raster};
use cadcraft_ui_egui::{CadApp, Services, menus};
use serde_json::json;

/// The app's own image decoder: it is set once for all the tests of this program.
fn decoder() {
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
}

/// A PNG file of 4 x 2 pixels.
fn png() -> Vec<u8> {
    cadcraft_io::raster::encode_png(&Raster::new(4, 2, vec![255; 32]).unwrap()).unwrap()
}

/// An app whose image picker counts its calls and answers `answer`.
fn app(answer: Option<String>) -> (CadApp, Rc<Cell<u32>>) {
    decoder();
    let picks = Rc::new(Cell::new(0));
    let counted = picks.clone();
    let services = Services {
        pick_image: Some(Box::new(move || {
            counted.set(counted.get() + 1);
            answer.clone()
        })),
        ..Services::default()
    };
    (CadApp::new(Session::new(), services), picks)
}

/// Where the host shows its dialogs without waiting (macOS sheets, #1527), IMAGEATTACH asks for
/// the image picker and starts once the answer arrives, in a later frame; a cancelled sheet
/// starts nothing.
#[test]
fn a_deferred_image_picker_starts_the_command_when_it_answers() {
    type Done = Box<dyn FnOnce(Option<String>) + Send>;
    decoder();
    let dir = std::env::temp_dir().join(format!("cadcraft-imageattach-sheet-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("photo.png");
    std::fs::write(&file, png()).unwrap();
    let asked: Rc<std::cell::RefCell<Vec<cadcraft_ui_egui::Pick>>> = Rc::default();
    let answer: Rc<std::cell::RefCell<Option<Done>>> = Rc::default();
    let (log, slot) = (asked.clone(), answer.clone());
    let services = Services {
        pick_image: Some(Box::new(|| None)),
        start_pick: Some(Box::new(move |pick, done| {
            log.borrow_mut().push(pick);
            *slot.borrow_mut() = Some(done);
        })),
        ..Services::default()
    };
    let mut app = CadApp::new(Session::new(), services);
    let ctx = egui::Context::default();

    menus::activate(&mut app, "imageattach");
    assert_eq!(asked.borrow().as_slice(), [cadcraft_ui_egui::Pick::Image]);
    assert!(app.session.running.is_none(), "nothing starts before the answer");
    (answer.borrow_mut().take().unwrap())(None);
    app.logic(&ctx);
    assert!(app.session.running.is_none(), "a cancelled sheet starts nothing");

    menus::activate(&mut app, "imageattach");
    (answer.borrow_mut().take().unwrap())(Some(file.to_string_lossy().into_owned()));
    app.logic(&ctx);
    let prompt = app.session.prompt_text();
    assert!(prompt.contains("Specify insertion point"), "{prompt}");
    app.session.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

fn images(app: &CadApp) -> usize {
    app.session.doc().map_or(0, |d| d.model.iter().filter(|e| matches!(e.kind, EntityKind::Image(_))).count())
}

#[test]
fn the_menu_picks_the_file_and_the_command_line_places_it() {
    let dir = std::env::temp_dir().join(format!("cadcraft-imageattach-picker-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("photo.png");
    std::fs::write(&file, png()).unwrap();
    let (mut app, picks) = app(Some(file.to_string_lossy().into_owned()));

    menus::activate(&mut app, "imageattach");
    assert_eq!(picks.get(), 1);
    let prompt = app.session.prompt_text();
    assert!(prompt.contains("Specify insertion point"), "{prompt}");
    app.cmdline("2,3");
    app.cmdline("8");
    app.cmdline("0");
    assert!(app.session.running.is_none());
    assert_eq!(images(&app), 1);
    let path = app.session.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i.path.clone()) } else { None });
    assert_eq!(path.as_deref(), Some(file.to_string_lossy().as_ref()), "an unsaved drawing keeps the full path");

    // Typed, it asks too.
    app.cmdline("IAT");
    assert_eq!(picks.get(), 2);
    app.session.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancelling_the_picker_attaches_nothing_and_json_never_picks() {
    let (mut app, picks) = app(None);
    menus::activate(&mut app, "imageattach");
    assert_eq!(picks.get(), 1);
    assert!(app.session.running.is_none(), "no prompt is left waiting");
    assert_eq!(images(&app), 0);

    let r = app.run("imageattach", json!({ "path": "nowhere.png" }));
    assert!(r.is_err(), "{r:?}");
    assert_eq!(picks.get(), 1, "a JSON call runs the command as it is");
}

/// With no file system (the web) there is no name to ask for: IMAGEATTACH says what to do instead
/// of leaving a prompt that could never read the file.
#[test]
fn without_a_file_system_it_says_what_to_do() {
    let mut app = CadApp::new(Session::new(), Services { no_file_system: true, ..Services::default() });
    menus::activate(&mut app, "imageattach");
    assert!(app.session.running.is_none());
    let log = &app.session.log;
    assert!(log.iter().any(|l| l.contains("no file system")) && log.iter().any(|l| l.contains("`data`")), "{log:?}");
    // Each line fits a narrow command history.
    assert!(log.iter().filter(|l| l.contains("IMAGEATTACH") || l.contains("Attach the image")).all(|l| l.chars().count() <= 60), "{log:?}");
}

#[test]
fn without_a_picker_the_command_line_asks_for_the_file() {
    let mut app = CadApp::new(Session::new(), Services::default());
    menus::activate(&mut app, "imageattach");
    let prompt = app.session.prompt_text();
    assert!(prompt.contains("Enter image file name"), "{prompt}");
    app.session.cancel();
}

/// A picked file whose name starts with a space, beside another without it: the picked one is
/// attached, though its name alone would be read without the space.
#[test]
fn a_picked_name_that_starts_with_a_space_is_not_taken_for_another_file() {
    let dir = std::env::temp_dir().join(format!("cadcraft-imageattach-space-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tall = cadcraft_io::raster::encode_png(&Raster::new(2, 6, vec![255; 48]).unwrap()).unwrap();
    std::fs::write(dir.join("photo.png"), png()).unwrap();
    std::fs::write(dir.join(" photo.png"), tall).unwrap();
    let (mut app, _) = app(Some(dir.join(" photo.png").to_string_lossy().into_owned()));
    app.session.state_mut().unwrap().path = Some(dir.join("plan.dxf").to_string_lossy().into_owned());
    menus::activate(&mut app, "imageattach");
    for _ in 0..3 {
        app.session.input(cadcraft_engine::Input::Enter).unwrap();
    }
    let sizes: Vec<_> = app
        .session
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Image(i) = &e.kind { Some((i.size.x, i.size.y)) } else { None })
        .collect();
    assert_eq!(sizes, [(2.0, 6.0)], "{:?}", app.session.log);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A picked file whose name the drawing can't keep is refused, not taken for the file whose name is
/// left without the space or the quotation mark.
#[cfg(unix)]
#[test]
fn a_picked_name_that_a_drawing_cannot_keep_is_refused() {
    let dir = std::env::temp_dir().join(format!("cadcraft-imageattach-odd-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    for name in ["photo.png", "photo.png ", "photo.png\"", "sub/photo.png", "sub\\photo.png"] {
        std::fs::write(dir.join(name), png()).unwrap();
    }
    for name in ["photo.png ", "photo.png\"", "sub\\photo.png"] {
        let (mut app, picks) = app(Some(dir.join(name).to_string_lossy().into_owned()));
        app.session.state_mut().unwrap().path = Some(dir.join("plan.dxf").to_string_lossy().into_owned());
        menus::activate(&mut app, "imageattach");
        assert_eq!(picks.get(), 1);
        assert!(app.status.as_ref().is_some_and(|(why, _)| why.contains("file name")), "{name:?}: {:?}", app.status);
        assert!(app.session.running.is_none(), "{name:?}: nothing is left waiting");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_image_dropped_on_a_drawing_is_attached_where_it_is_placed() {
    let dir = std::env::temp_dir().join(format!("cadcraft-imageattach-drop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (first, second) = (dir.join("site.PNG"), dir.join("plan.png"));
    std::fs::write(&first, png()).unwrap();
    std::fs::write(&second, b"not an image").unwrap();
    let (app, picks) = app(None);
    let mut h = drop_harness(app);
    h.run_steps(3);

    // A real drop puts the pointer over the drawing, where Escape reaches the command line.
    h.input_mut().events.push(egui::Event::PointerMoved(egui::pos2(450.0, 350.0)));
    // A command left waiting gives way, as it does to a command chosen from a menu.
    h.state_mut().start("line");
    drop_files(&mut h, &[&first, &second]);
    let app = h.state_mut();
    let prompt = app.session.prompt_text();
    assert!(prompt.contains("Specify insertion point"), "{prompt}");
    assert!(app.status.as_ref().is_some_and(|(msg, _)| msg.contains("Only site.PNG")), "{:?}", app.status);
    app.cmdline("2,3");
    assert!(app.session.prompt_text().contains("scale factor"));
    app.cmdline("8");
    assert!(app.session.prompt_text().contains("rotation angle"));
    app.cmdline("0");
    assert_eq!((images(app), app.session.docs.len(), picks.get()), (1, 1, 0), "one image, no new drawing, no picker");

    for ext in ["jpg", "JPEG", "bmp", "tif", "tiff"] {
        let path = dir.join(format!("site.{ext}"));
        image::RgbImage::new(4, 2).save(&path).unwrap();
        drop_files(&mut h, &[&path]);
        let app = h.state_mut();
        assert!(app.session.prompt_text().contains("Specify insertion point"), "{ext}: {:?}", app.session.log);
        app.cmdline("1,2");
        assert!(app.session.prompt_text().contains("scale factor"));
        app.cmdline("1");
        assert!(app.session.prompt_text().contains("rotation angle"));
        steps(&mut h, 1);
        assert_eq!(focused(&h), drawing(), "{ext}");
        tap(&mut h, egui::Key::Escape, egui::Modifiers::NONE);
        steps(&mut h, 3);
        assert!(h.state().session.running.is_none(), "{ext}: {:?}", h.state().session.log);
        assert_eq!(images(h.state()), 1);
    }

    // A damaged file is reported and leaves the drawing as it was.
    drop_files(&mut h, &[&second]);
    let app = h.state_mut();
    assert!(app.session.prompt_text().contains("Enter image file name"));
    app.session.cancel();
    assert_eq!(images(app), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_drop_on_start_or_a_non_image_uses_open() {
    let dir = std::env::temp_dir().join(format!("cadcraft-drop-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (start, name, data) in [(true, "photo.png", png()), (false, "notes.txt", b"not a drawing".to_vec())] {
        let path = dir.join(name);
        std::fs::write(&path, data).unwrap();
        let (mut app, _) = app(None);
        app.ui.start_tab = start;
        let mut h = drop_harness(app);
        h.run_steps(3);
        let before = h.state().session.state().unwrap().uid;
        drop_files(&mut h, &[&path]);
        let app = h.state_mut();
        assert!(app.session.running.is_none());
        super::typed_open::settle(app);
        // Which reader is installed depends on the other tests of this binary: it opens any file or none.
        let opened = app.session.state().unwrap().uid != before;
        assert!(opened || app.take_open_error().is_some(), "{name}: expected an ordinary open");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_image_dropped_with_other_files_goes_alone() {
    let dir = std::env::temp_dir().join(format!("cadcraft-drop-mixed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| dir.join(name);
    for name in ["site.png", "plan.pdf", "other.dxf"] {
        std::fs::write(file(name), png()).unwrap();
    }
    for names in [["site.png", "plan.pdf"], ["plan.pdf", "site.png"], ["site.png", "other.dxf"], ["other.dxf", "site.png"]] {
        let mut h = drop_harness(app(None).0);
        h.run_steps(3);
        drop_files(&mut h, &names.map(file).each_ref().map(|p| p.as_path()));
        let app = h.state();
        assert!(app.session.prompt_text().contains("Specify insertion point"), "{names:?}: {:?}", app.session.log);
        assert!(app.ui.dialog.is_none() && !app.opening.busy(), "{names:?}: nothing else starts");
        assert!(app.status.as_ref().is_some_and(|(msg, _)| msg.contains("Only site.png")), "{names:?}: {:?}", app.status);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The reason an image is refused stays: the status does not claim that it was the one taken.
#[cfg(unix)]
#[test]
fn a_dropped_image_whose_name_a_drawing_cannot_keep_is_refused() {
    let mut h = drop_harness(app(None).0);
    h.run_steps(3);
    drop_files(&mut h, &["sub\\photo.png", "good.png"].map(std::path::Path::new));
    let app = h.state();
    assert!(app.session.running.is_none(), "{:?}", app.session.log);
    assert!(app.status.as_ref().is_some_and(|(why, _)| why.contains("file name")), "{:?}", app.status);
}

#[cfg(unix)]
#[test]
fn a_non_unicode_image_in_a_mixed_drop_reports_the_skipped_files() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::Path};
    let mut h = drop_harness(app(None).0);
    h.run_steps(3);
    let image = Path::new(OsStr::from_bytes(b"bad\xff.png"));
    drop_files(&mut h, &[image, Path::new("other.dxf")]);
    let app = h.state();
    assert!(app.session.running.is_none());
    assert!(app.status.as_ref().is_some_and(|(msg, _)| msg.contains("Unicode") && msg.contains("other files")), "{:?}", app.status);
}

#[test]
fn a_dropped_image_waits_for_the_text_editor_and_for_the_updater() {
    let mut typing = app(None).0;
    typing.start("mtext");
    for corner in [(0.0, 0.0), (5.0, 5.0)] {
        typing.session.input(cadcraft_engine::Input::Point(cadcraft_geom::Vec2::new(corner.0, corner.1))).unwrap();
    }
    assert!(typing.session.editing_mtext().is_some(), "MTEXT asks for its text in the editor");
    let mut notice = app(None).0;
    notice.disable_updates();
    menus::activate(&mut notice, "ui.updates.check");
    assert!(notice.framework_dialogs.shows_modal(), "the updater's notice is up");
    for (what, app) in [("the text editor", typing), ("the updater", notice)] {
        let mut h = drop_harness(app);
        h.run_steps(3);
        let before = h.state().session.prompt_text();
        drop_files(&mut h, &[std::path::Path::new("site.png")]);
        let app = h.state();
        assert_eq!(app.session.prompt_text(), before, "{what}: the running command stays");
        assert!(app.status.as_ref().is_some_and(|(msg, _)| msg.contains("not attached")), "{what}: {:?}", app.status);
    }
}

#[test]
fn an_image_drop_leaves_a_waiting_lisp_routine_alone() {
    for (routine, prompt) in [(r#"(setq answer (getstring T "Name: "))"#, "Name"), (r#"(command "LINE" "0,0" pause)"#, "next point")] {
        let mut h = drop_harness(app(None).0);
        h.run_steps(3);
        h.state_mut().session.cmdline(routine).unwrap();
        let before = h.state().session.prompt_text();
        assert!(before.contains(prompt), "{before}");
        drop_files(&mut h, &["plan.dxf", "site.png"].map(std::path::Path::new));
        assert_eq!(h.state().session.prompt_text(), before);
        assert!(h.state().session.lisp_running(), "{routine}");
        assert!(h.state().status.as_ref().is_some_and(|(msg, _)| msg.contains("other files")));
    }
}

#[test]
fn an_image_drop_with_a_bad_first_file_does_not_claim_placement() {
    let mut h = drop_harness(app(None).0);
    h.run_steps(3);
    drop_files(&mut h, &["missing.png", "second.png"].map(std::path::Path::new));
    assert!(h.state().session.prompt_text().contains("Enter image file name"));
    assert!(h.state().status.as_ref().is_some_and(|(msg, _)| msg.contains("not attached") && msg.contains("other files")));
}

#[test]
fn an_image_drop_on_start_stays_an_open_after_selecting_a_drawing() {
    let (mut app, _) = app(None);
    let path = std::env::temp_dir().join("already-open.dxf");
    app.session.state_mut().unwrap().path = Some(path.to_string_lossy().into_owned());
    app.ui.start_tab = true;
    let mut h = drop_harness(app);
    h.run_steps(3);
    drop_files(&mut h, &[&path, std::path::Path::new("missing-site.png")]);
    let app = h.state_mut();
    assert!(!app.ui.start_tab);
    assert!(app.session.running.is_none());
    super::typed_open::settle(app);
    let error = app.take_open_error();
    assert!(error.as_ref().is_some_and(|e| e.contains("missing-site.png")), "the second file is opened too: {error:?}");
}
