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

/// A lock that can't be taken isn't held: it is tried again soon, and a crashed app's lock found
/// there then is taken over, not brought back to life by a heartbeat (#4836). A folder in the lock's
/// place stands for whatever is in the way.
#[test]
fn a_lock_that_could_not_be_taken_is_tried_again() {
    let dir = std::env::temp_dir().join(format!("cadcraft-lock-retry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Plan.dxf");
    std::fs::write(&file, cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap()).unwrap();
    let s = session_with(&file.to_string_lossy());
    let lock = lock_path(&file);
    std::fs::create_dir(&lock).unwrap();
    let (mut idle, mut locks) = (Locks::default(), Locks::with_heartbeat(Duration::ZERO));
    idle.sync(&s, "1-a");
    let heartbeat = Duration::from_secs(cadcraft_engine::drawlock::HEARTBEAT_SECS);
    assert!(idle.next_beat().is_some_and(|d| d < heartbeat / 2), "{:?}", idle.next_beat());
    locks.sync(&s, "2-b");
    assert!(locks.take_notes().is_empty());

    std::fs::remove_dir(&lock).unwrap();
    std::fs::write(&lock, r#"{"user":"u","host":"h","instance":"9-crashed","opened":0}"#).unwrap();
    let stale = SystemTime::now() - Duration::from_secs(cadcraft_engine::drawlock::STALE_SECS + 60);
    std::fs::OpenOptions::new().write(true).open(&lock).unwrap().set_modified(stale).unwrap();
    locks.sync(&s, "2-b");
    assert_eq!(holder(&file).map(|h| h.instance), Some("2-b".to_string()));
    locks.release_all("2-b");
    assert!(!lock.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An app that loses sight of its lock for a while (the shared folder can't be reached) and then
/// closes the drawing, or itself, before it tries again still takes its lock away.
#[test]
fn a_lock_out_of_sight_for_a_while_goes_with_the_drawing() {
    for quits in [false, true] {
        let dir = std::env::temp_dir().join(format!("cadcraft-lock-away-{quits}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Plan.dxf");
        std::fs::write(&file, cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap()).unwrap();
        let mut s = session_with(&file.to_string_lossy());
        let mut locks = Locks::with_heartbeat(Duration::ZERO);
        locks.sync(&s, "1-a");
        let (lock, aside) = (lock_path(&file), dir.join("aside"));
        std::fs::rename(&lock, &aside).unwrap();
        std::fs::create_dir(&lock).unwrap();
        locks.sync(&s, "1-a");
        std::fs::remove_dir(&lock).unwrap();
        std::fs::rename(&aside, &lock).unwrap();
        assert_eq!(holder(&file).map(|h| h.instance), Some("1-a".to_string()));
        if quits {
            locks.release_all("1-a");
        } else {
            s.execute("close", &json!({})).unwrap();
            locks.sync(&s, "1-a");
        }
        assert!(!lock.exists(), "quits: {quits}");
        let _ = std::fs::remove_dir_all(&dir);
    }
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
