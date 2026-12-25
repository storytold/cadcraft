//! An autosave holds the visual styles that a save of its version leaves out (#4870), written and
//! read by the real formats. In its own test binary because it installs those hooks for the whole
//! process.

use cadcraft_engine::Session;
use cadcraft_engine::autosave::{Autosaver, Job};
use cadcraft_engine::cmd::file::{IoHooks, SaveAs, set_dxf_compat_lost, set_io, set_recovery_write, set_write_as};
use serde_json::json;
#[path = "support/temp_dir.rs"]
mod temp_dir;

/// A DXF 2010 with a line and a visual style in the layout of 2010, and a header variable of the
/// autosave record's name, which means nothing. The values are made up.
const OLD: &str = "0\nSECTION\n2\nHEADER\n9\n$CADCRAFT_OLDERSTYLES\n1\n1\n9\n$ACADVER\n1\nAC1024\n9\n$HANDSEED\n5\n100\n0\nENDSEC\n0\nSECTION\n2\n\
    ENTITIES\n0\nLINE\n5\n30\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n0\n20\n0\n30\n0\n11\n10\n21\n5\n\
    31\n0\n0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n3\n\
    ACAD_VISUALSTYLE\n350\n20\n0\nDICTIONARY\n5\n20\n330\nC\n100\nAcDbDictionary\n3\nMyStyle\n350\n21\n0\n\
    VISUALSTYLE\n5\n21\n330\n20\n100\nAcDbVisualStyle\n2\nMyStyle\n70\n0\n71\n1\n72\n1\n73\n1\n90\n0\n40\n\
    1.0\n41\n0.5\n291\n0\n0\nENDSEC\n0\nEOF\n";

fn styles(s: &Session) -> usize {
    s.doc().unwrap().foreign.objects.iter().filter(|o| o.kind == "VISUALSTYLE").count()
}

/// SAVEAS 2018 keeps the styles in the open drawing. So does its autosave, and the drawing recovered
/// from it still leaves them out of a DXF 2018 and says so.
#[test]
fn an_autosave_after_a_save_in_a_newer_version_keeps_the_older_styles() {
    set_io(IoHooks {
        read: |b, n| cadcraft_io::read(b, n).map_err(|e| e.to_string()),
        write: |d, n| cadcraft_io::write(d, n).map_err(|e| e.to_string()),
        plot: None,
    });
    set_write_as(|d, n, o: &SaveAs| {
        cadcraft_io::write_with(d, n, &cadcraft_io::SaveOptions { version: o.version, binary: o.binary }).map_err(|e| e.to_string())
    });
    set_dxf_compat_lost(cadcraft_io::dxf_compat_lost);
    set_recovery_write(|d| cadcraft_io::write_recovery(d).map_err(|e| e.to_string()));
    let dir = temp_dir::TempDir::new("autosave-styles");
    let at = |name: &str| dir.path_str(name);
    dir.file("old.dxf", OLD);
    let mut s = Session::new();
    s.execute("open", &json!({ "path": at("old.dxf") })).unwrap();
    let r = s.execute("saveas", &json!({ "path": at("new.dxf"), "version": 2018 })).unwrap();
    assert_eq!(r["notSaved"], json!({ "VISUALSTYLE": 1 }));
    let saved = std::fs::read_to_string(at("new.dxf")).unwrap();
    assert!(!saved.contains("CADCRAFT_OLDERSTYLES"), "only an autosave has the record");
    s.execute("line", &json!({ "points": [[1, 1], [7, 3]] })).unwrap();

    // Twice: the autosave of a recovered drawing is no different.
    for round in 0..2 {
        assert_eq!(styles(&s), 1, "round {round}");
        let mut a = Autosaver::new(format!("7{round}-a"));
        a.plan(&s, 0.0, 1, &at("auto"));
        let jobs = a.plan(&s, 60.0, 1, &at("auto"));
        let path = jobs.iter().find_map(|j| if let Job::Write { path, .. } = j { Some(path.clone()) } else { None }).unwrap();
        a.perform(jobs);
        while a.writing() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        a.reap();
        assert!(a.failures().next().is_none());
        s = Session::empty();
        s.execute("recover", &json!({ "path": path, "copy": true })).unwrap();
        s.execute("line", &json!({ "points": [[1, 2], [7, 4]] })).unwrap();
    }
    assert_eq!(styles(&s), 1);
    let r = s.execute("saveas", &json!({ "path": at("again.dxf"), "version": 2018 })).unwrap();
    assert_eq!(r["notSaved"], json!({ "VISUALSTYLE": 1 }), "the recovered drawing knows where its style came from");
    let saved = std::fs::read_to_string(at("again.dxf")).unwrap();
    assert!(!saved.contains("MyStyle") && !saved.contains("CADCRAFT_OLDERSTYLES"));
}
