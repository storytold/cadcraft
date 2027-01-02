//! An autosave holds the visual styles that a save of its version leaves out (#4870), written and
//! read by the real formats. In its own test binary because it installs those hooks for the whole
//! process. A style that came in with a block goes by the version of the block's file (#4966).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::autosave::{Autosaver, Job};
use cadcraft_engine::cmd::file::{IoHooks, SaveAs, set_dxf_compat_lost, set_io, set_recovery_write, set_write_as};
use cadcraft_engine::doc::foreign::{Foreign, ForeignExtra, ForeignObject};
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Block, Drawing, Entity, EntityKind, Handle, Insert, Line, RawTag};
use cadcraft_io::{SaveOptions, Version};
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

fn hooks() {
    set_io(IoHooks {
        read: |b, n| cadcraft_io::read(b, n).map_err(|e| e.to_string()),
        write: |d, n| cadcraft_io::write(d, n).map_err(|e| e.to_string()),
        plot: None,
    });
    set_write_as(|d, n, o: &SaveAs| cadcraft_io::write_with(d, n, &SaveOptions { version: o.version, binary: o.binary }).map_err(|e| e.to_string()));
    set_dxf_compat_lost(cadcraft_io::dxf_compat_lost);
    set_recovery_write(|d| cadcraft_io::write_recovery(d).map_err(|e| e.to_string()));
}

/// Autosave the drawing in `s` as app `instance`, and recover it in a new session.
fn recovered(s: &Session, instance: &str, folder: &str) -> Session {
    let mut a = Autosaver::new(instance);
    a.plan(s, 0.0, 1, folder);
    let jobs = a.plan(s, 60.0, 1, folder);
    let path = jobs.iter().find_map(|j| if let Job::Write { path, .. } = j { Some(path.clone()) } else { None }).unwrap();
    a.perform(jobs);
    while a.writing() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    a.reap();
    assert!(a.failures().next().is_none());
    let mut s = Session::empty();
    s.execute("recover", &json!({ "path": path, "copy": true })).unwrap();
    s
}

/// The names of the visual styles in `f`, sorted.
fn names(f: &Foreign) -> Vec<&str> {
    let styles = f.objects.iter().filter(|o| o.kind == "VISUALSTYLE");
    let mut names: Vec<_> = styles.filter_map(|o| o.tags.iter().find(|t| t.code == 2)).map(|t| t.value.as_str()).collect();
    names.sort_unstable();
    names
}

/// SAVEAS 2018 to `path`: the saved file, and how many visual styles the save says it left out.
fn saved_2018(s: &mut Session, path: &str) -> (Drawing, u64) {
    let r = s.execute("saveas", &json!({ "path": path, "version": 2018 })).unwrap();
    (cadcraft_io::read(&std::fs::read(path).unwrap(), path).unwrap(), r["notSaved"]["VISUALSTYLE"].as_u64().unwrap_or(0))
}

/// A `version` file with a block whose extension dictionary holds the visual style `style`, in the
/// layout of 2010 whatever the version. The values are made up.
fn block_file(dir: &temp_dir::TempDir, style: &str, version: Version) -> String {
    let object = |handle, kind: &str, tags: &str| ForeignObject {
        handle: Handle(handle),
        kind: kind.into(),
        tags: tags.split('|').filter_map(|t| t.split_once(' ')).map(|(c, v)| RawTag { code: c.parse().unwrap(), value: v.into() }).collect(),
    };
    let part = format!("{}_PART", style.to_uppercase());
    let mut d = Drawing::new_metric();
    let mut block = Block::new(&part);
    block.entities.push(Entity::new(Handle(0x7001), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
    d.blocks.insert(part.clone(), Arc::new(block));
    let insert: Insert = serde_json::from_value(json!({ "block": &part, "insert": [0, 0, 0] })).unwrap();
    d.model.push(Entity::new(Handle(0x7101), EntityKind::Insert(insert)));
    d.handseed = 0x9000;
    let f = Arc::make_mut(&mut d.foreign);
    f.targets.insert(Handle(0x7E00), ("BLOCK_RECORD".into(), part.clone()));
    f.records.insert(("BLOCK_RECORD".into(), part), ForeignExtra { xdict: Some(Handle(0x7F00)), ..Default::default() });
    f.objects.push(object(0x7F00, "DICTIONARY", "5 7F00|330 7E00|100 AcDbDictionary|3 STYLE|360 7F01"));
    let values = "70 0|71 1|72 1|73 1|90 0|40 1.0|41 0.5|291 0";
    f.objects.push(object(0x7F01, "VISUALSTYLE", &format!("5 7F01|330 7F00|100 AcDbVisualStyle|2 {style}|{values}")));
    let name = format!("{style}.dxf");
    let bytes = cadcraft_io::write_with(&d, &name, &SaveOptions { version: Some(version), binary: false }).unwrap();
    dir.file(&name, bytes)
}

fn insert(s: &mut Session, file: &str) {
    s.execute("insert", &json!({ "file": file, "at": [0, 0] })).unwrap();
}

/// A block's visual style goes by the version of the block's file and the drawing's own style by the
/// drawing's: a DXF 2018 leaves out the one from 2010 and says so, whichever it is.
#[test]
fn a_style_that_came_with_a_block_is_judged_by_the_blocks_file() {
    hooks();
    let dir = temp_dir::TempDir::new("block-styles");
    for (drawing, block, kept) in [("AC1032", Version::R2010, "MyStyle"), ("AC1024", Version::R2018, "Part")] {
        let file = dir.file("drawing.dxf", OLD.replace("AC1024", drawing));
        let mut s = Session::new();
        s.execute("open", &json!({ "path": file })).unwrap();
        insert(&mut s, &block_file(&dir, "Part", block));
        assert_eq!(names(&s.doc().unwrap().foreign), ["MyStyle", "Part"]);
        let (file, left_out) = saved_2018(&mut s, &dir.path_str("out.dxf"));
        assert_eq!((names(&file.foreign), left_out), (vec![kept], 1), "{block:?} block in a {drawing} drawing");
    }
}

/// An autosave, of a version before or after the change of layout, keeps every style and says which
/// came from where, so the recovered drawing saves as the one that was open.
#[test]
fn an_autosave_keeps_where_the_styles_of_blocks_came_from() {
    hooks();
    let dir = temp_dir::TempDir::new("block-styles-autosave");
    for version in [2010, 2018] {
        let mut s = Session::new();
        s.execute("open", &json!({ "path": dir.file("drawing.dxf", OLD) })).unwrap();
        insert(&mut s, &block_file(&dir, "From2010", Version::R2010));
        insert(&mut s, &block_file(&dir, "From2018", Version::R2018));
        s.execute("saveas", &json!({ "path": dir.path_str("own.dxf"), "version": version })).unwrap();
        s.execute("line", &json!({ "points": [[1, 1], [7, 3]] })).unwrap();
        // Twice: the autosave of a recovered drawing is no different.
        for round in 0..2 {
            s = recovered(&s, &format!("8{round}-a"), &dir.path_str("auto"));
            assert_eq!(names(&s.doc().unwrap().foreign), ["From2010", "From2018", "MyStyle"], "{version}, round {round}");
            s.execute("line", &json!({ "points": [[1, 2], [7, 4]] })).unwrap();
        }
        let (file, left_out) = saved_2018(&mut s, &dir.path_str("again.dxf"));
        assert_eq!((names(&file.foreign), left_out), (vec!["From2018"], 2), "autosaved as {version}");
    }
}

/// SAVEAS 2018 keeps the styles in the open drawing. So does its autosave, and the drawing recovered
/// from it still leaves them out of a DXF 2018 and says so.
#[test]
fn an_autosave_after_a_save_in_a_newer_version_keeps_the_older_styles() {
    hooks();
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
        s = recovered(&s, &format!("7{round}-a"), &at("auto"));
        s.execute("line", &json!({ "points": [[1, 2], [7, 4]] })).unwrap();
    }
    assert_eq!(styles(&s), 1);
    let r = s.execute("saveas", &json!({ "path": at("again.dxf"), "version": 2018 })).unwrap();
    assert_eq!(r["notSaved"], json!({ "VISUALSTYLE": 1 }), "the recovered drawing knows where its style came from");
    let saved = std::fs::read_to_string(at("again.dxf")).unwrap();
    assert!(!saved.contains("MyStyle") && !saved.contains("CADCRAFT_OLDERSTYLES"));
}

/// SAVEAS 2010 keeps a style that a DXF 2018 has in this layout, and a later SAVEAS 2018 keeps it
/// too. So does the drawing recovered from the autosave between the two.
#[test]
fn an_autosave_after_a_save_in_an_older_version_keeps_where_the_styles_came_from() {
    hooks();
    let dir = temp_dir::TempDir::new("autosave-older");
    let mut s = Session::new();
    s.execute("open", &json!({ "path": dir.file("drawing.dxf", OLD.replace("AC1024", "AC1032")) })).unwrap();
    s.execute("saveas", &json!({ "path": dir.path_str("older.dxf"), "version": 2010 })).unwrap();
    s.execute("line", &json!({ "points": [[1, 1], [7, 3]] })).unwrap();
    let mut s = recovered(&s, "90-a", &dir.path_str("auto"));
    let (file, left_out) = saved_2018(&mut s, &dir.path_str("again.dxf"));
    assert_eq!((names(&file.foreign), left_out), (vec!["MyStyle"], 0));
}

/// A drawing's next handles can be those of objects kept from its file, which a file CADCraft wrote
/// numbers above its seed. The autosave's record takes none of them, and leaves the seed alone.
#[test]
fn the_autosave_record_takes_no_kept_objects_handle() {
    hooks();
    let dir = temp_dir::TempDir::new("autosave-handles");
    let mut s = Session::new();
    s.execute("open", &json!({ "path": dir.file("drawing.dxf", OLD) })).unwrap();
    insert(&mut s, &block_file(&dir, "Part", Version::R2018));
    let read = |d: &Drawing| cadcraft_io::read(&cadcraft_io::write_recovery(d).unwrap(), "recovery.dxf").unwrap();
    // Read back from a write that numbers the kept objects anew, they are above the seed.
    let mut numbered_anew = Drawing::clone(s.doc().unwrap());
    std::sync::Arc::make_mut(&mut numbered_anew.foreign).keep_handles = false;
    let mut d = read(&numbered_anew);
    let older = |d: &Drawing| {
        let styles = d.foreign.objects.iter().filter(|o| o.kind == "VISUALSTYLE");
        let from_older = |h| {
            let source = d.foreign.style_source(h);
            source.older || source.version.as_deref() == Some("AC1024")
        };
        let mut all: Vec<_> = styles.map(|o| (o.tags.iter().find(|t| t.code == 2).unwrap().value.clone(), from_older(o.handle))).collect();
        all.sort_unstable();
        all
    };
    let expected = [("MyStyle".to_string(), true), ("Part".to_string(), false)];
    assert_eq!(older(&d), expected);
    let mut kept: Vec<u64> = d.foreign.objects.iter().map(|o| o.handle.0).collect();
    kept.sort_unstable();
    assert!(kept[0] > d.handseed);
    for seed in kept.into_iter().flat_map(|h| [h - 1, h]) {
        d.handseed = seed;
        let back = read(&d);
        assert_eq!((older(&back), back.handseed), (expected.to_vec(), seed), "next handle {seed:X}");
        assert_eq!(back.foreign.objects.len(), d.foreign.objects.len(), "next handle {seed:X}");
    }
}
