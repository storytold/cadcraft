//! Drawing Recovery after a crash (#406): autosave files a stopped app left behind are listed;
//! Open makes an unsaved copy whose file stays until it is saved, Discard deletes the file.
//! A recovered file belongs to the window that opened it: no other window offers or deletes it.
//! SAVETIME and SAVEFILEPATH are process-wide, so the tests take turns.

use std::path::Path;
use std::time::Duration;

use cadcraft_engine::Session;
use cadcraft_engine::autosave;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::doc::Drawing;
use cadcraft_engine::file_access::{AutomationRoots, confine};
use cadcraft_ui_egui::{CadApp, Services};
use serde_json::json;

static FOLDER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Wait for the other tests, then install the file hooks (a file holding `broken` can't be read)
/// and make an empty autosave folder.
fn folder(tag: &str) -> (std::sync::MutexGuard<'static, ()>, std::path::PathBuf) {
    let turn = FOLDER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    set_io(IoHooks {
        read: |bytes, _| if bytes == b"broken" { Err("damaged".into()) } else { Ok(Drawing::new_metric()) },
        write: |_, _| Ok(b"0\nEOF\n".to_vec()),
        plot: None,
    });
    let dir = std::env::temp_dir().join(format!("cadcraft-recovery-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    autosave::set_savefilepath(&dir.to_string_lossy());
    (turn, dir)
}

/// A CADCraft window just started as app instance `instance`.
fn window(dir: &Path, instance: &str) -> CadApp {
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.enable_autosave(dir);
    app.autosave.as_mut().unwrap().instance = instance.to_string();
    app
}

fn listed(app: &CadApp, drawing: &str) -> usize {
    app.recovery.items.iter().position(|r| r.drawing == drawing).unwrap()
}

/// The drawings a window started now would offer.
fn offered(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = autosave::recoverable(dir, "").into_iter().map(|r| r.drawing).collect();
    names.sort();
    names
}

#[test]
fn a_recovered_file_is_safe_from_a_second_window() {
    let (_turn, dir) = folder("windows");
    for name in ["Plan.dxf_1-a_3.sv$", "Site.dwg_1-a_4.sv$", "Awake.dxf_4-d_1.sv$"] {
        std::fs::write(dir.join(name), b"0\nEOF\n").unwrap();
    }
    std::fs::write(dir.join("Broken.dxf_1-a_5.sv$"), b"broken").unwrap();
    std::fs::write(dir.join("Typed.dxf_1-a_6.sv$"), b"0\nEOF\n").unwrap();
    // Both windows show the list before either acts on it.
    let (mut a, mut b) = (window(&dir, "2-a"), window(&dir, "3-b"));
    assert_eq!((a.recovery.items.len(), b.recovery.items.len()), (5, 5));

    a.recover_item(listed(&a, "Plan.dxf")).unwrap();
    let site = a.recovery.items[listed(&a, "Site.dwg")].path.clone();
    a.run("drawingrecovery", json!({ "action": "open", "path": site })).unwrap();
    assert!(a.recovery.items.iter().all(|r| r.path != site), "opened, so no longer listed");
    let typed = json!({ "action": "open", "path": a.recovery.items[listed(&a, "Typed.dxf")].path });
    assert_eq!(a.cmdline(&format!("DRAWINGRECOVERY {typed}")), None);
    assert_eq!(offered(&dir), ["Awake.dxf", "Broken.dxf"], "not the files of a running window");
    let own = a.run("drawingrecovery", json!({})).unwrap();
    assert_eq!(own["files"].as_array().map(Vec::len), Some(2), "nor by the window that recovered them: {own}");

    b.discard_item(listed(&b, "Plan.dxf"));
    assert!(b.recover_item(listed(&b, "Site.dwg")).is_err());
    assert!(b.session.docs.is_empty() && b.recovery.items.iter().all(|r| r.drawing != "Site.dwg"));
    let kept = a.autosave.as_ref().unwrap().files();
    assert!(kept.len() == 3 && kept.iter().all(|f| Path::new(f).exists()), "{kept:?}");

    // An app that only looked stopped (its lock was old) is back when Discard is clicked.
    std::fs::write(dir.join("4-d.lock"), b"4").unwrap();
    b.discard_item(listed(&b, "Awake.dxf"));
    assert!(dir.join("Awake.dxf_4-d_1.sv$").exists());

    // A file that can't be opened stays on offer.
    assert!(a.recover_item(listed(&a, "Broken.dxf")).is_err());
    assert!(a.recovery.items.iter().any(|r| r.drawing == "Broken.dxf"));
    assert_eq!(offered(&dir), ["Broken.dxf"]);

    // The first window crashes too: its recovered drawings are offered again.
    drop(a);
    assert_eq!(offered(&dir), ["Broken.dxf", "Plan.dxf", "Site.dwg", "Typed.dxf"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_drawing_whose_file_cannot_be_taken_over_gets_one_of_its_own() {
    let (_turn, dir) = folder("own-copy");
    let left = dir.join("Plan.dxf_1-a_3.sv$");
    std::fs::write(&left, b"0\nEOF\n").unwrap();
    // No lock file can be made while a folder holds its name.
    std::fs::create_dir(dir.join("2-a.lock")).unwrap();
    let mut app = window(&dir, "2-a");
    app.recover_item(0).unwrap();
    let saver = app.autosave.as_mut().unwrap();
    for _ in 0..500 {
        if !saver.writing() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let own = saver.files();
    assert!(own.len() == 1 && Path::new(&own[0]).exists(), "{own:?}");
    assert!(left.exists() && !own.contains(&left.to_string_lossy().to_string()), "the file left behind isn't touched");
    // Without a lock file another window takes the new file too, once the folder is old.
    assert!(app.status.as_ref().is_some_and(|(text, _)| text.contains("Save As")), "a warning");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without a recovery copy of its own the drawing opens with a warning, in the window and in the
/// command's result; the file left behind stays, and SAVETIME 0 still writes nothing.
#[test]
fn a_recovered_drawing_without_a_new_copy_opens_with_a_warning() {
    let (_turn, dir) = folder("unprotected");
    let left = dir.join("Plan.dxf_1-a_3.sv$");
    std::fs::write(&left, b"0\nEOF\n").unwrap();
    // No lock file can be made while a folder holds its name, so the file can't be claimed.
    let block_lock = |instance: &str| std::fs::create_dir(dir.join(format!("{instance}.lock"))).unwrap();
    let minutes = autosave::savetime();

    autosave::set_savetime(0);
    block_lock("2-a");
    let mut off = window(&dir, "2-a");
    let listed_file = json!({ "action": "open", "path": off.recovery.items[0].path });
    let by_command = off.run("drawingrecovery", listed_file);
    let mut by_list = window(&dir, "2-a");
    let opened = by_list.recover_item(0);
    autosave::set_savetime(minutes);
    opened.unwrap();
    let result = by_command.unwrap();
    let warning = result["warnings"].as_array().and_then(|w| w.last()?.as_str()).expect("a warning in the result");
    let shown = |app: &CadApp| app.status.as_ref().map(|(text, _)| text.clone());
    assert_eq!([shown(&off), shown(&by_list)], [Some(warning.to_string()), Some(warning.to_string())]);
    assert!(off.autosave.as_ref().unwrap().files().is_empty() && left.exists(), "autosave stays off, the file stays");

    // Autosave is on, but its folder can't be made: a file holds the name.
    block_lock("3-b");
    let mut full = window(&dir, "3-b");
    std::fs::write(dir.join("file"), b"").unwrap();
    autosave::set_savefilepath(&dir.join("file").to_string_lossy());
    let opened = full.recover_item(0);
    autosave::set_savefilepath(&dir.to_string_lossy());
    opened.unwrap();
    assert_eq!(shown(&full).as_deref(), Some(warning));
    assert!(left.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent's click on Open in the list is refused as the command is, even when it may read the
/// file: taking the file over would write outside the agent's write folder.
#[test]
fn an_agent_held_to_its_folders_cannot_open_from_the_list() {
    let (_turn, dir) = folder("agent");
    let left = dir.join("Plan.dxf_1-a_3.sv$");
    std::fs::write(&left, b"0\nEOF\n").unwrap();
    let mut app = window(&dir, "2-a");
    let roots = AutomationRoots::new(Some(&dir), None).unwrap();

    assert!(confine(roots.as_ref(), || app.recover_item(0)).is_err());
    assert!(left.exists() && app.recovery.items.len() == 1, "the file keeps its name and stays listed");
    app.recover_item(0).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn recovery_list_opens_copies_and_discards_files() {
    let (_turn, dir) = folder("ui");
    // The host's folder is used when SAVEFILEPATH isn't set.
    autosave::set_savefilepath("");
    let plan = dir.join("Plan.dxf_1-a_3.sv$");
    let site = dir.join("Site.dwg_1-a_4.sv$");
    for f in [&plan, &site] {
        std::fs::write(f, b"0\nEOF\n").unwrap();
    }
    // A copy of the app that is still running keeps its lock fresh: its files are not offered.
    std::fs::write(dir.join("Other.dxf_2-b_1.sv$"), b"0\nEOF\n").unwrap();
    std::fs::write(dir.join("2-b.lock"), b"2").unwrap();

    let mut app = CadApp::new(Session::empty(), Services::default());
    app.enable_autosave(&dir);
    assert_eq!(autosave::savefilepath(), dir.to_string_lossy());
    let names: Vec<_> = app.recovery.items.iter().map(|r| r.drawing.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");

    let i = names.iter().position(|n| n == "Plan.dxf").unwrap();
    app.recover_item(i).unwrap();
    assert_eq!(app.recovery.items.len(), 1);
    let st = app.session.state().unwrap();
    assert_eq!((st.title.as_str(), st.path.as_deref()), ("Plan.dxf", None));
    assert!(st.is_dirty(), "a recovered drawing is an unsaved copy");
    let own = app.autosave.as_ref().unwrap().files();
    assert!(own.len() == 1 && Path::new(&own[0]).exists(), "a file stays until the recovered drawing is saved: {own:?}");
    assert!(!plan.exists(), "it is this window's now");

    app.discard_item(0);
    assert!(app.recovery.items.is_empty());
    assert!(!site.exists(), "Discard deletes the file");
    assert!(app.recover_item(0).is_err());

    // Saving the recovered drawing (no unsaved changes left) deletes its file.
    let st = app.session.state_mut().unwrap();
    st.saved = st.doc.clone();
    app.autosave.as_mut().unwrap().tick(&app.session);
    assert!(!Path::new(&own[0]).exists());

    // Exiting normally removes this app's files; the running copy's file stays.
    app.shutdown_autosave();
    assert!(dir.join("Other.dxf_2-b_1.sv$").exists());
    let _ = std::fs::remove_dir_all(&dir);

    // SAVETIME and SAVEFILEPATH survive restarts (process-wide, so checked in this one test).
    cadcraft_ui_egui::autosave::load_prefs(r#"{"savetime": 25, "saveFilePath": "/tmp/cc-autosave-prefs"}"#);
    assert_eq!(autosave::savetime(), 25);
    let saved = cadcraft_ui_egui::autosave::prefs_json();
    cadcraft_ui_egui::autosave::load_prefs("not json");
    cadcraft_ui_egui::autosave::load_prefs(r#"{"savetime": "often"}"#);
    assert_eq!(autosave::savetime(), 25, "bad values are ignored");
    cadcraft_ui_egui::autosave::load_prefs(r#"{"savetime": 0}"#);
    assert_eq!(autosave::savetime(), 0);
    cadcraft_ui_egui::autosave::load_prefs(&saved);
    assert_eq!((autosave::savetime(), autosave::savefilepath().as_str()), (25, "/tmp/cc-autosave-prefs"));
}
