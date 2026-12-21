//! Adapted from adirbiton's CADCraft #2096 (c30a7d7d, same licence).
//! DIMDISASSOCIATE on dimensions whose association CADCraft keeps without modelling it (FF1): the
//! kept DIMASSOC goes, so the saved file's dimension is no longer associative; UNDO brings it back.

#[path = "../../../io/tests/it/support/dimassoc.rs"]
mod fixture;

use cadcraft_doc::Handle;
use cadcraft_engine::Session;
use serde_json::json;

/// DIMDISASSOCIATE drops only the chosen dimension's kept DIMASSOC; UNDO brings it back.
#[test]
fn disassociating_drops_the_kept_association() -> Result<(), Box<dyn std::error::Error>> {
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read_dxf(fixture::source().as_bytes())?, "kept", None);
    let kept = |s: &Session, h: u64| s.doc().map(|d| d.foreign.has_dimassoc(Handle(h)));
    assert!(kept(&s, 0x51)? && kept(&s, 0x31)?);
    let r = s.execute("dimdisassociate", &json!({ "handles": ["51"] }))?;
    assert_eq!(r["disassociated"], 1);
    assert!(!kept(&s, 0x51)? && kept(&s, 0x31)?, "only the chosen dimension's");
    let text = cadcraft_io::write_dxf(s.doc()?);
    assert_eq!(fixture::written(&text)?, [("31".into(), "30".into())]);
    s.execute("undo", &json!({}))?;
    assert!(kept(&s, 0x51)?);
    s.execute("redo", &json!({}))?;
    assert!(!kept(&s, 0x51)?);
    Ok(())
}

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn mixed() -> TestResult<Session> {
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read_dxf(fixture::mixed().as_bytes())?, "mixed", None);
    Ok(s)
}

/// Read the output again to test persisted state, including the slot of the editable end.
fn saved(s: &Session) -> TestResult<(bool, Vec<String>)> {
    let d = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc()?).as_bytes())?;
    let h = Handle(0x51);
    let Some(cadcraft_doc::EntityKind::Dimension(dm)) = d.entity(h).map(|e| &e.kind) else { return Err("dimension missing".into()) };
    Ok((d.foreign.has_dimassoc(h), dm.assoc.iter().map(|a| a.point.clone()).collect()))
}

#[test]
fn mixed_detach_reassociate_erase_and_undo() -> TestResult {
    let mut s = mixed()?;
    let original = (true, vec!["p14".to_owned()]);
    assert_eq!(saved(&s)?, original);
    for (cmd, args, expected) in [
        ("dimdisassociate", json!({"handles":["51"]}), vec![]),
        ("dimreassociate", json!({"handles":["51"]}), vec!["p13".to_owned(), "p14".to_owned()]),
        ("erase", json!({"handles":["50"]}), vec!["p14".to_owned()]),
        ("grip.move", json!({"handle":"51","index":0,"to":[-3,20]}), vec!["p14".to_owned()]),
        ("grip.move", json!({"handle":"51","index":1,"to":[13,20]}), vec![]),
        ("erase", json!({"handles":["52"]}), vec![]),
    ] {
        let result = s.execute(cmd, &args)?;
        if cmd == "dimdisassociate" {
            assert_eq!(result["disassociated"], 1);
        }
        let changed = (false, expected);
        assert_eq!(saved(&s)?, changed, "{cmd}");
        if cmd == "erase" {
            let text = cadcraft_io::write_dxf(s.doc()?);
            let mut links = vec![("31".into(), "30".into())];
            if !changed.1.is_empty() {
                links.push(("51".into(), "52".into()));
            }
            assert_eq!(fixture::written(&text)?, links);
            assert_eq!(text.lines().any(|line| line == "ASSOC"), !changed.1.is_empty());
        }
        s.execute("undo", &json!({}))?;
        assert_eq!(saved(&s)?, original, "undo {cmd}");
        s.execute("redo", &json!({}))?;
        assert_eq!(saved(&s)?, changed, "redo {cmd}");
        s.execute("undo", &json!({}))?;
    }
    Ok(())
}

#[test]
fn whole_group_transforms_carry_the_perpendicular_and_its_last_point() -> TestResult {
    // The same vertical line, this time the rotated line in WALL. Neither pick
    // is editable when the second one is nearest instead of endpoint.
    let nested = fixture::mixed()
        .replace("0\nDIMENSION\n5\n51", "0\nINSERT\n5\n53\n8\n0\n2\nWALL\n10\n0\n20\n15\n50\n90\n0\nDIMENSION\n5\n51")
        .replace("331\n50\n", "331\n53\n331\n30\n")
        .replace("72\n1\n331\n52", "72\n10\n331\n52");
    for (src, first) in [(fixture::mixed(), "50"), (nested, "53")] {
        let mut s = Session::empty();
        s.open_drawing(cadcraft_io::read_dxf(src.as_bytes())?, "group", None);
        let handles = [first, "51", "52"];
        for (cmd, args, x, y) in [
            ("move", json!({"handles":handles,"delta":[5,8]}), [5., 15., 15.], [28.; 3]),
            ("rotate", json!({"handles":handles,"base":[0,0],"angle":90}), [-20.; 3], [0., 10., 10.]),
            ("scale", json!({"handles":handles,"base":[0,0],"factor":2}), [0., 20., 20.], [40.; 3]),
            ("mirror", json!({"handles":handles,"p1":[0,0],"p2":[0,1],"erase":true}), [0., -10., -10.], [20.; 3]),
        ] {
            s.execute(cmd, &args)?;
            let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc()?).as_bytes())?;
            let a = back.foreign.dimassocs.get(&Handle(0x51)).and_then(Option::as_ref).ok_or("missing group association")?;
            for (code, expected) in [(10, x), (20, y)] {
                let actual = a.body.iter().filter(|t| t.code == code).map(|t| t.value.parse::<f64>()).collect::<Result<Vec<_>, _>>()?;
                assert_eq!(actual.len(), 3);
                assert!(actual.iter().zip(expected).all(|(p, q)| (p - q).abs() < 1e-8), "{cmd} {actual:?}");
            }
            s.execute("undo", &json!({}))?;
        }
    }
    Ok(())
}

#[test]
fn mirrored_copies_use_the_new_objects_and_never_the_originals() -> TestResult {
    for complete in [true, false] {
        let mut s = mixed()?;
        let mut handles = vec!["51", "52"];
        if complete {
            handles.push("50");
        }
        let r = s.execute("mirror", &json!({"handles":handles,"p1":[5,0],"p2":[5,1]}))?;
        let copy = |i: usize| r["handles"][i].as_str().and_then(Handle::parse_hex).ok_or("missing copy");
        let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc()?).as_bytes())?;
        let dim = copy(0)?;
        let Some(cadcraft_doc::EntityKind::Dimension(dm)) = back.entity(dim).map(|e| &e.kind) else { return Err("dimension missing".into()) };
        assert_eq!(dm.assoc.iter().map(|a| a.handle).collect::<Vec<_>>(), [copy(1)?]);
        assert_eq!(back.foreign.has_dimassoc(dim), complete);
        if let Some(Some(a)) = back.foreign.dimassocs.get(&dim) {
            assert_eq!(a.sources, [copy(1)?, copy(2)?].into());
        }
        assert!(back.foreign.has_dimassoc(Handle(0x51)));
    }
    Ok(())
}

#[test]
fn the_editable_end_follows_its_source_and_the_other_is_preserved() -> TestResult {
    let mut s = mixed()?;
    s.execute("line", &json!({"points":[[90,90],[100,100]]}))?;
    assert_eq!(saved(&s)?, (true, vec!["p14".to_owned()]));
    s.execute("move", &json!({"handles":["52"], "delta":[5,0]}))?;
    let cadcraft_doc::EntityKind::Dimension(dm) = &s.doc()?.entity(Handle(0x51)).ok_or("dimension missing")?.kind else {
        return Err("dimension missing".into());
    };
    assert_eq!((dm.p13.x, dm.p14.x), (0., 15.));
    assert_eq!(saved(&s)?, (true, vec!["p14".to_owned()]));
    let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc()?).as_bytes())?;
    let mut s = Session::empty();
    s.open_drawing(reopened, "reopened", None);
    s.execute("move", &json!({"handles":["52"], "delta":[3,0]}))?;
    let cadcraft_doc::EntityKind::Dimension(dm) = &s.doc()?.entity(Handle(0x51)).ok_or("dimension missing")?.kind else {
        return Err("dimension missing".into());
    };
    assert_eq!(dm.p14.x, 18.);
    Ok(())
}

#[test]
fn undoing_a_grip_edit_after_erase_restores_only_the_surviving_end() -> TestResult {
    let mut s = mixed()?;
    s.execute("erase", &json!({"handles":["50"]}))?;
    s.execute("grip.move", &json!({"handle":"51","index":1,"to":[15,20]}))?;
    assert_eq!(saved(&s)?, (false, vec![]));
    s.execute("undo", &json!({}))?;
    assert_eq!(saved(&s)?, (false, vec!["p14".to_owned()]));
    s.execute("redo", &json!({}))?;
    assert_eq!(saved(&s)?, (false, vec![]));
    Ok(())
}

#[test]
fn moving_a_detached_origin_back_is_not_undo() -> TestResult {
    let mut s = mixed()?;
    for x in [2, -2] {
        s.execute("move", &json!({"handles":["51"], "delta":[x,0]}))?;
        assert_eq!(saved(&s)?, (false, vec![]));
    }
    Ok(())
}

#[test]
fn document_bytes_reports_invalidated_paths_but_not_deliberate_detach() -> TestResult {
    use cadcraft_engine::cmd::file::{IoHooks, set_io};
    set_io(IoHooks {
        read: |bytes, name| cadcraft_io::read(bytes, name).map_err(|e| e.to_string()),
        write: |drawing, name| cadcraft_io::write(drawing, name).map_err(|e| e.to_string()),
        plot: None,
    });
    let mut s = mixed()?;
    let warns = |s: &mut Session| -> TestResult<bool> {
        let result = s.execute("document.bytes", &json!({"format":"dxf"}))?;
        Ok(result["warnings"].to_string().contains("DIMASSOC"))
    };
    assert!(!warns(&mut s)?);
    s.execute("erase", &json!({"handles":["50"]}))?;
    assert!(warns(&mut s)?);
    assert!(warns(&mut s)?, "repeated output must still warn");
    s.execute("undo", &json!({}))?;
    assert!(!warns(&mut s)?);
    s.execute("redo", &json!({}))?;
    assert!(warns(&mut s)?);
    s.execute("undo", &json!({}))?;
    s.execute("dimdisassociate", &json!({"handles":["51"]}))?;
    assert!(!warns(&mut s)?);
    Ok(())
}
