//! Drawing locks (#540): an app with a drawing open keeps a lock beside it; another app opening
//! the same drawing is told who has it, without taking the lock; the lock goes when the drawing
//! closes, and a stale one is taken over.

use std::time::{Duration, SystemTime};

use cadcraft_engine::Session;
use cadcraft_engine::autosave::{self, Autosaver};
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use cadcraft_engine::drawlock::{Locks, holder, lock_path};
use serde_json::json;

#[path = "support/temp_dir.rs"]
mod temp_dir;

#[cfg(any(unix, windows))]
fn make_link(target: &str, link: &std::path::Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    // ERROR_PRIVILEGE_NOT_HELD on Windows without Developer Mode or the symlink privilege.
    #[cfg(windows)]
    if made.as_ref().is_err_and(|e| e.raw_os_error() == Some(1314)) {
        eprintln!("Windows did not grant permission to create a symbolic link");
        return false;
    }
    made.expect("create the test symlink");
    true
}

#[cfg(any(unix, windows))]
#[test]
fn drawing_locks_follow_the_file_through_an_alias_and_release_the_original_lock() {
    let dir = temp_dir::TempDir::new("lock-alias");
    let data = cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap();
    let real = dir.file("Real.dxf", &data);
    let alias = dir.join("Alias.dxf");
    if !make_link(&real, &alias) {
        return;
    }
    let mut s = session_with(&alias.to_string_lossy());
    s.lock_instance = Some("first".into());
    let mut locks = Locks::with_heartbeat(Duration::ZERO);
    locks.sync(&s, "first");
    assert_eq!(holder(std::path::Path::new(&real)).unwrap().instance, "first");
    // An older window opening the link looks beside the link, so a copy is kept there.
    let beside_alias = |instance: &str| {
        let text = std::fs::read(lock_path(&alias)).ok()?;
        (serde_json::from_slice::<serde_json::Value>(&text).ok()?["instance"] == instance).then_some(())
    };
    assert!(beside_alias("first").is_some());
    let mut other = session_with(&real);
    let r = other.execute("open", &json!({"path": alias})).unwrap();
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("open in CADCraft by")), "{r}");
    assert_eq!(other.execute("whohas", &json!({"path": alias})).unwrap()["holder"]["instance"], "first");
    let mut second = Locks::default();
    second.sync(&other, "second");
    assert_eq!(second.take_notes().len(), 1);
    let refusal = other.execute("saveas", &json!({"path": alias})).unwrap_err();
    assert!(refusal.to_string().contains("open in CADCraft by"), "{refusal}");
    assert!(alias.is_symlink());
    second.release_all("second");
    let r = s.execute("qsave", &json!({})).unwrap();
    assert!(r.get("warnings").is_none_or(|w| w.as_array().unwrap().is_empty()), "{r}");
    // Another window can replace the copy beside the alias even though this window holds
    // the real file. Skipping our own lock must not hide the other window's.
    let before = std::fs::read(&real).unwrap();
    std::fs::write(lock_path(&alias), br#"{"user":"test","host":"test","instance":"legacy","opened":1}"#).unwrap();
    assert_eq!(s.execute("whohas", &json!({})).unwrap()["holder"]["instance"], "legacy");
    s.execute("line", &json!({"points": [[0, 0], [1, 1]]})).unwrap();
    let refusal = s.execute("qsave", &json!({})).unwrap_err();
    assert!(refusal.to_string().contains("test on test"), "{refusal}");
    assert_eq!(std::fs::read(&real).unwrap(), before);
    std::fs::remove_file(lock_path(&alias)).unwrap();
    // The original lock must still be released if the alias is replaced before close.
    std::fs::remove_file(&alias).unwrap();
    std::fs::write(&alias, data).unwrap();
    locks.sync(&s, "first");
    assert_eq!(holder(std::path::Path::new(&real)).unwrap().instance, "first");
    s.execute("open", &json!({"path": alias})).unwrap();
    locks.sync(&s, "first");
    assert_eq!(holder(&alias).unwrap().instance, "first");
    locks.release_all("first");
    assert!(!lock_path(std::path::Path::new(&real)).exists());
    assert!(!lock_path(&alias).exists());

    // The copy beside a link is renewed, left to others and removed with the drawing.
    {
        let dir = temp_dir::TempDir::new("lock-copy");
        let real = dir.file("Real.dxf", cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap());
        let alias = dir.join("Alias.dxf");
        assert!(make_link(&real, &alias));
        let (primary, copy) = (lock_path(std::path::Path::new(&real)), lock_path(&alias));
        let modified = |p: &std::path::Path| std::fs::metadata(p).unwrap().modified().unwrap();
        let age = |p: &std::path::Path| {
            let old = SystemTime::now() - Duration::from_secs(30);
            std::fs::OpenOptions::new().write(true).open(p).unwrap().set_modified(old).unwrap();
            modified(p)
        };
        let mut s = session_with(&alias.to_string_lossy());
        let mut locks = Locks::with_heartbeat(Duration::ZERO);
        locks.sync(&s, "first");
        assert!(primary.exists() && copy.exists());

        // Both follow the heartbeat.
        let (before_primary, before_copy) = (age(&primary), age(&copy));
        locks.sync(&s, "first");
        assert!(modified(&primary) > before_primary && modified(&copy) > before_copy);

        // A lock another window put beside the link is neither renewed nor removed.
        let foreign = br#"{"user":"test","host":"other","instance":"second","opened":1}"#;
        std::fs::write(&copy, foreign).unwrap();
        let before = age(&copy);
        locks.sync(&s, "first");
        assert_eq!((std::fs::read(&copy).unwrap(), modified(&copy)), (foreign.to_vec(), before));
        locks.release_all("first");
        assert!(!primary.exists());
        assert_eq!(std::fs::read(&copy).unwrap(), foreign);
        std::fs::remove_file(&copy).unwrap();

        // Closing the drawing takes both away.
        locks.sync(&s, "first");
        assert!(primary.exists() && copy.exists());
        s.execute("close", &json!({})).unwrap();
        locks.sync(&s, "first");
        assert!(!primary.exists() && !copy.exists());
    }
}

#[cfg(any(unix, windows))]
#[test]
fn an_older_alias_lock_is_seen_only_where_the_sidecar_can_be_read() {
    use cadcraft_engine::file_access::{AutomationRoots, confine};

    let dir = temp_dir::TempDir::new("lock-legacy");
    let elsewhere = temp_dir::TempDir::new("other-lock");
    let file = dir.file("Real.dxf", cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap());
    let alias = dir.join("Alias.dxf");
    if !make_link(&file, &alias) {
        return;
    }
    let mut s = session_with(&file);
    // A window can have other tabs open while handling an agent's confined input.
    let mut locks = Locks::default();
    confine(Some(&AutomationRoots::none()), || locks.sync(&s, "another"));
    assert!(!lock_path(std::path::Path::new(&file)).exists());
    let lock = lock_path(&alias);
    let data = serde_json::to_vec(&json!({"user": "test", "host": "test", "instance": "legacy", "opened": 1})).unwrap();
    std::fs::write(&lock, &data).unwrap();
    s.execute("open", &json!({"path": alias})).unwrap();
    locks.sync(&s, "another");
    assert_eq!(locks.take_notes().len(), 1);
    assert!(!lock_path(std::path::Path::new(&file)).exists());
    let roots = AutomationRoots::new(Some(&dir), None).unwrap();
    confine(roots.as_ref(), || {
        assert_eq!(s.execute("whohas", &json!({"path": alias})).unwrap()["holder"]["instance"], "legacy");
        std::fs::remove_file(&lock).unwrap();
        assert!(make_link(&elsewhere.file("external", data), &lock));
        assert!(s.execute("whohas", &json!({"path": alias})).unwrap()["holder"].is_null());
        let r = s.execute("open", &json!({"path": alias})).unwrap();
        assert!(!r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("open in CADCraft by")), "{r}");
    });

    let roots = AutomationRoots::new(None, Some(&dir)).unwrap();
    confine(roots.as_ref(), || {
        let before = std::fs::read(&file).unwrap();
        s.execute("line", &json!({"points": [[0, 0], [1, 1]]})).unwrap();
        let err = s.execute("saveas", &json!({"path": alias})).unwrap_err().to_string();
        assert!(err.contains("lock") && err.contains("overwrite") && !err.contains("test on test"), "{err}");
        assert_eq!(std::fs::read(&file).unwrap(), before);
        s.execute("saveas", &json!({"path": alias, "overwrite": true})).unwrap();
        assert_ne!(std::fs::read(&file).unwrap(), before);
    });
}

#[cfg(any(unix, windows))]
#[test]
fn saving_through_a_dangling_link_checks_the_missing_drawings_lock() {
    let dir = temp_dir::TempDir::new("missing-target");
    let bytes = cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap();
    let from = dir.file("From.dxf", &bytes);
    let to = dir.file("Destination.dxf", &bytes);
    let alias = dir.join("Alias.dxf");
    if !make_link("Destination.dxf", &alias) {
        return;
    }
    let mut owner = Locks::default();
    let open = session_with(&to);
    owner.sync(&open, "first");
    std::fs::remove_file(&to).unwrap();
    let mut s = session_with(&from);
    s.execute("line", &json!({"points": [[0, 0], [3, 1]]})).unwrap();
    let err = s.execute("saveas", &json!({"path": alias})).unwrap_err();
    assert!(err.to_string().contains("open in CADCraft by"), "{err}");
    assert!(!std::path::Path::new(&to).exists());
    assert!(s.state().unwrap().is_dirty());
    owner.release_all("first");
    // A missing destination alone must not prevent Save As.
    s.execute("saveas", &json!({"path": alias})).unwrap();
    assert!(alias.is_symlink() && std::path::Path::new(&to).is_file());
}

#[cfg(any(unix, windows))]
#[test]
fn an_export_name_cannot_bypass_a_lock_on_the_target_drawing() {
    use cadcraft_engine::file_access::{AutomationRoots, confine};

    let dir = temp_dir::TempDir::new("export-alias");
    let bytes = cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap();
    let from = dir.file("From.dxf", &bytes);
    let to = dir.file("Locked.dxf", &bytes);
    let alias = dir.join("Preview.svg");
    if !make_link(&to, &alias) {
        return;
    }
    let mut owner = Locks::default();
    owner.sync(&session_with(&to), "first");
    let mut s = session_with(&from);
    s.execute("line", &json!({"points": [[0, 0], [3, 1]]})).unwrap();
    let roots = AutomationRoots::new(Some(&dir), Some(&dir)).unwrap();
    confine(roots.as_ref(), || {
        LOCK_DURING_WRITE.set(true);
        let err = s.execute("saveas", &json!({"path": alias})).unwrap_err();
        assert!(err.to_string().contains("open in CADCraft by"), "{err}");
        assert!(LOCK_DURING_WRITE.get(), "a locked target must be refused before encoding");
        owner.release_all("first");
        let err = s.execute("saveas", &json!({"path": alias})).unwrap_err();
        assert!(err.to_string().contains("test on other"), "{err}");
        assert!(!LOCK_DURING_WRITE.get(), "the writer published a lock on the target");
        assert_eq!(std::fs::read(&to).unwrap(), bytes);
        s.execute("saveas", &json!({"path": dir.join("Other.svg")})).unwrap();
    });
    assert!(s.state().unwrap().is_dirty());
    assert_eq!(s.state().unwrap().path.as_deref(), Some(from.as_str()));
}

#[test]
fn fresh_unreadable_locks_require_consent_and_are_not_claimed_or_refreshed() {
    let dir = temp_dir::TempDir::new("unreadable-lock");
    let bytes = cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap();
    let path = dir.file("Plan.dxf", &bytes);
    let lock = lock_path(path.as_ref());
    let mut s = session_with(&path);
    s.execute("line", &json!({"points": [[0, 0], [3, 1]]})).unwrap();
    let mut locks = Locks::with_heartbeat(Duration::ZERO);
    locks.sync(&s, "ours");
    let mut oversized = br#"{"user":"private","host":"other","instance":"another","opened":1}"#.to_vec();
    oversized.resize(8192, b' ');
    for broken in [Vec::new(), br#"{"user":"private","#.to_vec(), oversized] {
        std::fs::write(&lock, &broken).unwrap();
        let recent = SystemTime::now() - Duration::from_secs(15);
        std::fs::OpenOptions::new().write(true).open(&lock).unwrap().set_modified(recent).unwrap();
        let modified = std::fs::metadata(&lock).unwrap().modified().unwrap();
        let who = s.execute("whohas", &json!({})).unwrap();
        assert_eq!(who["unavailable"], true, "{who}");
        let err = s.execute("qsave", &json!({})).unwrap_err().to_string();
        assert!(err.contains("could not be checked") && !err.contains("private"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        locks.sync(&s, "ours");
        assert_eq!(std::fs::read(&lock).unwrap(), broken);
        assert_eq!(std::fs::metadata(&lock).unwrap().modified().unwrap(), modified);
    }
    s.execute("qsave", &json!({"overwrite": true})).unwrap();
    assert_ne!(std::fs::read(&path).unwrap(), bytes);
    let stale = SystemTime::now() - Duration::from_secs(cadcraft_engine::drawlock::STALE_SECS + 60);
    std::fs::OpenOptions::new().write(true).open(&lock).unwrap().set_modified(stale).unwrap();
    locks.sync(&s, "ours");
    assert_eq!(holder(path.as_ref()).unwrap().instance, "ours");
    locks.release_all("ours");
}

#[test]
fn a_closed_tab_waiting_for_lock_cleanup_gets_no_more_heartbeats() {
    use cadcraft_engine::file_access::{AutomationRoots, confine};

    let dir = temp_dir::TempDir::new("deferred-release");
    let file = dir.file("Former.dxf", cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap());
    let mut s = session_with(&file);
    let mut a = Autosaver::new("window").with_locks(Locks::with_heartbeat(Duration::ZERO));
    a.tick(&s);
    let lock = lock_path(std::path::Path::new(&file));
    s.execute("close", &json!({})).unwrap();
    confine(Some(&AutomationRoots::none()), || a.tick(&s));
    // The confined frame could not remove the lock. The window still owns its cleanup.
    let old = SystemTime::now() - Duration::from_secs(30);
    std::fs::OpenOptions::new().write(true).open(&lock).unwrap().set_modified(old).unwrap();
    let before = std::fs::metadata(&lock).unwrap().modified().unwrap();
    a.refresh_held_drawing_locks();
    assert_eq!(std::fs::metadata(&lock).unwrap().modified().unwrap(), before);
    a.tick(&s);
    assert!(!lock.exists(), "an unrestricted frame releases the old lock");
    a.shutdown();
}

#[cfg(any(unix, windows))]
#[test]
fn saving_through_a_retargeted_link_moves_the_lock_after_the_write() {
    let dir = temp_dir::TempDir::new("lock-move");
    let bytes = cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap();
    let first = dir.file("first.dxf", &bytes);
    let next = dir.file("next.dxf", &bytes);
    let alias = dir.join("alias.dxf");
    if !make_link(&first, &alias) {
        return;
    }
    let mut s = session_with(&alias.to_string_lossy());
    s.lock_instance = Some("window".into());
    let mut locks = Locks::default();
    locks.sync(&s, "window");
    std::fs::remove_file(&alias).unwrap();
    assert!(make_link(&next, &alias));
    locks.sync(&s, "window");
    assert!(holder(first.as_ref()).is_some() && holder(next.as_ref()).is_none());

    s.execute("line", &json!({"points": [[0, 0], [5, 2]]})).unwrap();
    s.execute("qsave", &json!({"overwrite": true})).unwrap();
    assert_eq!(std::fs::read(&first).unwrap(), bytes);
    assert_ne!(std::fs::read(&next).unwrap(), bytes);
    locks.sync(&s, "window");
    assert!(holder(first.as_ref()).is_none());
    assert_eq!(holder(next.as_ref()).unwrap().instance, "window");
    locks.release_all("window");
}

#[test]
fn a_lock_published_while_preparing_the_drawing_stops_save_as() {
    let dir = temp_dir::TempDir::new("lock-during-save");
    let bytes = cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap();
    let from = dir.file("from.dxf", &bytes);
    let to = dir.file("to.dxf", &bytes);
    let mut s = session_with(&from);
    s.execute("line", &json!({"points": [[0, 0], [5, 2]]})).unwrap();
    // Only this test asks the writer for a specific version.
    cadcraft_engine::cmd::file::set_write_as(|drawing, path, _| {
        std::fs::write(lock_path(path.as_ref()), br#"{"user":"test","host":"other","instance":"second","opened":1}"#).unwrap();
        cadcraft_io::write(drawing, path).map_err(|e| e.to_string())
    });
    let err = s.execute("saveas", &json!({"path": to, "version": 2018})).unwrap_err();
    assert!(err.to_string().contains("test on other"), "{err}");
    assert_eq!(std::fs::read(&to).unwrap(), bytes);
    assert_eq!(s.state().unwrap().path.as_deref(), Some(from.as_str()));
    assert!(s.state().unwrap().is_dirty());
}

// Only the exporting thread can request a lock to appear during serialization.
thread_local! {
    static LOCK_DURING_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn session_with(path: &str) -> Session {
    set_io(IoHooks {
        read: |b, n| cadcraft_io::read(b, n).map_err(|e| e.to_string()),
        write: |d, n| {
            if LOCK_DURING_WRITE.take() {
                let target = std::fs::canonicalize(n).unwrap();
                std::fs::write(lock_path(&target), br#"{"user":"test","host":"other","instance":"second","opened":1}"#).unwrap();
            }
            cadcraft_io::write(d, n).map_err(|e| e.to_string())
        },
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
