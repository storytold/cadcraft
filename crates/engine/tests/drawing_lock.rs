//! Drawing locks (#540): an app with a drawing open keeps a lock beside it; another app opening
//! the same drawing is told who has it, without taking the lock; the lock goes when the drawing
//! closes, and a stale one is taken over.

use std::time::{Duration, SystemTime};

use cadcraft_engine::Session;
use cadcraft_engine::autosave::{self, Autosaver};
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::drawlock::{Locks, holder, lock_path};
use serde_json::json;

fn session_with(path: &str) -> Session {
    set_io(IoHooks {
        read: |b, n| cadcraft_io::read(b, n).map_err(|e| e.to_string()),
        write: |d, n| cadcraft_io::write(d, n).map_err(|e| e.to_string()),
        plot: None,
    });
    let mut s = Session::new();
    s.execute("open", &json!({ "path": path })).unwrap();
    s
}

#[test]
fn a_second_app_is_told_who_has_the_drawing_and_the_lock_follows_the_first() {
    let dir = std::env::temp_dir().join(format!("cadcraft-lock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Shared Plan.dxf");
    std::fs::write(&file, cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap()).unwrap();
    let path = file.to_string_lossy().to_string();
    let now = Duration::ZERO;

    let mut a = session_with(&path);
    let mut la = Locks::with_heartbeat(now);
    la.sync(&a, "1-a");
    assert!(lock_path(&file).file_name().unwrap().to_string_lossy().starts_with(".Shared Plan.dxf"));
    assert_eq!(holder(&file).map(|h| h.instance), Some("1-a".to_string()));
    assert!(la.take_notes().is_empty());

    // A second app opening it is told, and the lock stays the first app's.
    let b = session_with(&path);
    let mut lb = Locks::with_heartbeat(now);
    lb.sync(&b, "2-b");
    let notes = lb.take_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].starts_with("Shared Plan.dxf is also open by ") && notes[0].contains("UTC"), "{}", notes[0]);
    lb.sync(&b, "2-b");
    assert!(lb.take_notes().is_empty(), "said once");
    assert_eq!(holder(&file).map(|h| h.instance), Some("1-a".to_string()));
    // WHOHAS names the holder.
    let mut b = b;
    // A `path` that isn't a file path is refused, not taken as the current drawing.
    assert!(b.execute("whohas", &json!({ "path": 7 })).is_err());
    let r = b.execute("whohas", &json!({})).unwrap();
    assert_eq!(r["holder"]["instance"], "1-a");

    // Releasing what isn't ours leaves it alone.
    lb.release_all("2-b");
    assert_eq!(holder(&file).map(|h| h.instance), Some("1-a".to_string()));

    // The first app closes the drawing: its lock goes, and the second takes it.
    a.execute("close", &json!({})).unwrap();
    la.sync(&a, "1-a");
    assert!(holder(&file).is_none());
    lb.sync(&b, "2-b");
    assert_eq!(holder(&file).map(|h| h.instance), Some("2-b".to_string()));

    // A lock left by a crashed app (not touched for a while) is taken over without a note.
    let stale = SystemTime::now() - Duration::from_secs(cadcraft_engine::drawlock::STALE_SECS + 60);
    std::fs::OpenOptions::new().write(true).open(lock_path(&file)).unwrap().set_modified(stale).unwrap();
    assert!(holder(&file).is_none(), "stale");
    let c = session_with(&path);
    let mut lc = Locks::with_heartbeat(now);
    lc.sync(&c, "3-c");
    assert!(lc.take_notes().is_empty());
    assert_eq!(holder(&file).map(|h| h.instance), Some("3-c".to_string()));
    // The app whose lock was taken over notices on its next heartbeat and doesn't touch it.
    lb.sync(&b, "2-b");
    assert_eq!(lb.take_notes().len(), 1, "told who has it now");
    assert_eq!(holder(&file).map(|h| h.instance), Some("3-c".to_string()));
    lc.release_all("3-c");
    assert!(!lock_path(&file).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An idle app with every drawing saved (and SAVETIME 0) still wakes up for the lock heartbeat:
/// otherwise its lock goes stale and another app takes the drawing over without a word.
#[test]
fn an_idle_app_wakes_up_for_the_lock_heartbeat() {
    let dir = std::env::temp_dir().join(format!("cadcraft-lock-idle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Saved Plan.dxf");
    std::fs::write(&file, cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap()).unwrap();
    let s = session_with(&file.to_string_lossy());
    assert!(!s.docs.iter().any(|d| d.is_dirty()), "nothing to autosave");
    autosave::set_savetime(0);
    let beat = Duration::from_secs(2);
    let mut a = Autosaver::new("1-idle").with_locks(Locks::with_heartbeat(beat));
    let wait = a.tick(&s);
    assert_eq!(holder(&file).map(|h| h.instance), Some("1-idle".to_string()));
    assert!(wait.is_some_and(|d| d <= beat), "{wait:?}");
    a.shutdown();
    assert!(!lock_path(&file).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Plants the lock a running app would keep on `file`, without running one (no second process, no
/// exclusive file): the record's content and a fresh modification time are all `holder` reads.
fn plant_lock(file: &std::path::Path, who: &cadcraft_engine::drawlock::Holder) {
    std::fs::write(lock_path(file), serde_json::to_vec(who).unwrap()).unwrap();
}

/// #4583: a session that holds no lock itself (the CLI, MCP) must not open or save over a drawing
/// another app has open without saying so.
#[test]
fn headless_open_warns_and_save_refuses_over_another_apps_lock() {
    let dir = std::env::temp_dir().join(format!("cadcraft-lock-headless-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Shared Plan.dxf");
    std::fs::write(&file, cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap()).unwrap();
    let path = file.to_string_lossy().to_string();
    session_with(&path); // registers the IO hooks

    // No lock: nothing to say, and a save goes through.
    let mut s = Session::new();
    let r = s.execute("open", &json!({ "path": path })).unwrap();
    assert_eq!(r["warnings"], json!([]));
    s.execute("qsave", &json!({})).unwrap();

    // Another app (a pid that is not this process's, on any computer) has it open.
    let mut other = cadcraft_engine::drawlock::me("1-other");
    other.user = "Alice".to_string();
    other.host = "OTHER-PC".to_string();
    plant_lock(&file, &other);
    let mut s = Session::new();
    let r = s.execute("open", &json!({ "path": path })).unwrap();
    let warnings = r["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("Shared Plan.dxf") && w.contains("Alice") && w.contains("OTHER-PC"))),
        "{warnings:?}"
    );

    // A save onto that file is refused before anything is written, and says who and how to go on.
    let before = std::fs::read(&file).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [5, 5]] })).unwrap();
    for cmd in ["qsave", "saveas"] {
        let params = if cmd == "saveas" { json!({ "path": path }) } else { json!({}) };
        let e = s.execute(cmd, &params).unwrap_err().to_string();
        assert!(e.contains("Alice") && e.contains("overwrite"), "{e}");
        assert_eq!(std::fs::read(&file).unwrap(), before, "{cmd} wrote despite the lock");
    }
    // Another name is free; `overwrite: true` goes ahead.
    s.execute("saveas", &json!({ "path": dir.join("Copy.dxf").to_string_lossy() })).unwrap();
    let mut s2 = Session::new();
    s2.execute("open", &json!({ "path": path })).unwrap();
    s2.execute("line", &json!({ "points": [[0, 0], [9, 9]] })).unwrap();
    s2.execute("saveas", &json!({ "path": path, "overwrite": true })).unwrap();
    assert_ne!(std::fs::read(&file).unwrap(), before, "overwrite: true saves");

    // A stale lock (its app is gone) is ignored.
    plant_lock(&file, &other);
    let stale = SystemTime::now() - Duration::from_secs(cadcraft_engine::drawlock::STALE_SECS + 60);
    std::fs::OpenOptions::new().write(true).open(lock_path(&file)).unwrap().set_modified(stale).unwrap();
    let mut s3 = Session::new();
    assert_eq!(s3.execute("open", &json!({ "path": path })).unwrap()["warnings"], json!([]));
    s3.execute("qsave", &json!({})).unwrap();

    // This process's own lock (the window holding it) is not another app's.
    let mut mine = cadcraft_engine::drawlock::me(&format!("{}-self", std::process::id()));
    mine.user = "Alice".to_string();
    plant_lock(&file, &mine);
    let mut s4 = Session::new();
    assert_eq!(s4.execute("open", &json!({ "path": path })).unwrap()["warnings"], json!([]));
    s4.execute("qsave", &json!({})).unwrap();

    // A session that says its window keeps the locks (and tells the user itself) is left alone.
    plant_lock(&file, &other);
    let mut s5 = Session::new();
    s5.window_locks = true;
    assert_eq!(s5.execute("open", &json!({ "path": path })).unwrap()["warnings"], json!([]));
    s5.execute("qsave", &json!({})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
