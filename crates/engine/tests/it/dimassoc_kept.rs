//! Adapted from adirbiton's CADCraft #2096 (c30a7d7d, same licence).
//! DIMDISASSOCIATE on dimensions whose association CADCraft keeps without modelling it (FF1): the
//! kept DIMASSOC goes, so the saved file's dimension is no longer associative; UNDO brings it back.

#[path = "../../../io/tests/it/support/dimassoc.rs"]
mod fixture;

use cadcraft_doc::Handle;
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::dimassoc_warning;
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

const OUTPUTS: [&str; 2] = ["out.dxf", "out.dwg"];

fn blank_ends() -> String {
    fixture::mixed().replace("40\n1\n10\n10\n20\n20\n30\n0\n75\n0\n", "40\n1\n10\n0\n20\n0\n30\n0\n75\n0\n")
}

fn variants() -> [String; 2] {
    [fixture::mixed(), blank_ends()]
}

fn dimension(d: &cadcraft_doc::Drawing, h: Handle) -> TestResult<&cadcraft_doc::Dimension> {
    let Some(cadcraft_doc::EntityKind::Dimension(dm)) = d.entity(h).map(|e| &e.kind) else { return Err("dimension missing".into()) };
    Ok(dm)
}

#[test]
fn moving_only_the_start_leaves_the_blank_end_valid() -> TestResult {
    let mut s = from_input(&blank_ends())?;
    s.execute("grip.move", &json!({"handle":"52","index":0,"to":[-3,20]}))?;
    let mut notes = Vec::new();
    for path in OUTPUTS {
        let back = round_trip(&s, path)?;
        let Some(cadcraft_doc::EntityKind::Line(line)) = back.entity(Handle(0x52)).map(|e| &e.kind) else { return Err("missing line".into()) };
        assert_eq!((line.a.x, line.a.y, line.b.x, line.b.y), (-3., 20., 10., 20.));
        assert_eq!(dimension(&back, Handle(0x51))?.p14, line.b);
        assert_eq!(mixed_points(&back)?, [0., 20., 0., 0., 0., 0.]);
        notes.push(dimassoc_warning(s.doc()?, path));
    }
    assert_eq!(notes, [None, None]);
    Ok(())
}

#[test]
fn sliding_under_a_perpendicular_with_a_blank_last_point_is_quiet() -> TestResult {
    let mut s = from_input(&blank_ends())?;
    s.execute("move", &json!({"handles":["50"],"delta":[0,3]}))?;
    let mut notes = Vec::new();
    for path in OUTPUTS {
        assert_eq!(mixed_points(&round_trip(&s, path)?)?, [0., 20., 0., 0., 0., 0.]);
        notes.push(dimassoc_warning(s.doc()?, path));
    }
    assert_eq!(notes, [None, None]);
    Ok(())
}

fn translated_blank_ends() -> TestResult<Session> {
    let mut s = from_input(&blank_ends())?;
    s.execute("move", &json!({"handles":["50","51","52"],"delta":[7,9]}))?;
    Ok(s)
}

#[test]
fn translated_blank_end_reopens_as_end_without_xdata() -> TestResult {
    use cadcraft_doc::AssocSnap;
    let s = translated_blank_ends()?;
    cadcraft_io::dwg_worker::allow_in_process();
    let mut results = Vec::new();
    for path in OUTPUTS {
        let back = without_xdata(&s, path)?;
        let dm = dimension(&back, Handle(0x51))?;
        let link = dm.assoc.iter().find(|l| l.point == "p14").ok_or("missing p14")?;
        assert_eq!(link.handle, Handle(0x52));
        results.push((mixed_points(&back)?, link.snap.clone()));
    }
    assert_eq!(results, vec![(vec![7., 29., 0., 0., 0., 0.], AssocSnap::End); 2]);
    Ok(())
}

#[test]
fn reopened_blank_dependent_follows_an_editable_end() -> TestResult {
    let s = translated_blank_ends()?;
    let mut results = Vec::new();
    for path in OUTPUTS {
        let mut reopened = Session::empty();
        reopened.open_drawing(round_trip(&s, path)?, "translated", None);
        reopened.execute("move", &json!({"handles":["52"],"delta":[5,0]}))?;
        for _ in 0..2 {
            results.push((mixed_points(&round_trip(&reopened, path)?)?, dimassoc_warning(reopened.doc()?, path)));
        }
    }
    assert_eq!(results, vec![(vec![7., 29., 22., 29., 22., 29.], None); 4]);
    Ok(())
}

#[test]
fn nearest_does_not_require_a_perpendicular_last_point() -> TestResult {
    let mut notes = Vec::new();
    for input in variants() {
        let mut s = from_input(&input.replace("72\n8\n331\n50", "72\n10\n331\n50"))?;
        s.execute("move", &json!({"handles":["52"],"delta":[0,4]}))?;
        s.execute("move", &json!({"handles":["50"],"delta":[0,3]}))?;
        for path in OUTPUTS {
            assert_eq!(mixed_points(&round_trip(&s, path)?)?, [0., 20., 10., 24., 10., 24.]);
            notes.push(dimassoc_warning(s.doc()?, path));
        }
    }
    assert_eq!(notes, vec![None; 4]);
    Ok(())
}

#[test]
fn wblock_reports_only_written_dimensions_that_lose_records() -> TestResult {
    enable_io();
    let dir = crate::temp_dir::TempDir::new("kept-wblock");
    let mut s = from_input(&blank_ends())?;
    let mut results = Vec::new();
    for (args, count) in [
        (json!({"handles":["50","51","52"]}), 1),
        (json!({"handles":["51"]}), 1),
        (json!({"handles":["50","52"]}), 0),
        (json!({"name":"WALL"}), 1),
        (json!({"name":"*"}), 0),
    ] {
        for name in OUTPUTS {
            let mut params = args.clone();
            let path = dir.path_str(name);
            params["path"] = json!(path);
            let result = s.execute("wblock", &params)?;
            let back = cadcraft_io::read(&std::fs::read(&path)?, &path)?;
            if args["name"] == "*" {
                assert!(back.foreign.has_dimassoc(Handle(0x51)));
            } else {
                assert!(back.foreign.dimassocs.is_empty());
                assert_eq!(back.model.iter().filter(|e| matches!(e.kind, cadcraft_doc::EntityKind::Dimension(_))).count(), count);
            }
            let notes = result["warnings"].to_string();
            results.push((args.clone(), name, count, notes));
        }
    }
    assert!(
        results.iter().all(|(_, _, count, notes)| {
            notes.matches("Lost imported links on 1 dimension(s) (DIMASSOC)").count() == *count && notes.matches("DIMASSOC").count() == *count
        }),
        "{results:?}"
    );
    Ok(())
}

#[test]
fn blank_ends_survive_group_edits_undo_and_redo() -> TestResult {
    let handles = ["50", "51", "52"];
    for (cmd, args) in [
        ("rotate", json!({"handles":handles,"base":[5,5],"angle":90})),
        ("scale", json!({"handles":handles,"base":[5,5],"factor":2})),
        ("mirror", json!({"handles":handles,"p1":[5,0],"p2":[5,1],"erase":true})),
    ] {
        let mut s = from_input(&blank_ends())?;
        s.execute(cmd, &args)?;
        for action in [None, Some("undo"), Some("redo")] {
            if let Some(action) = action {
                s.execute(action, &json!({}))?;
            }
            check_notice(&s, false)?;
            for path in OUTPUTS {
                let back = round_trip(&s, path)?;
                let points = mixed_points(&back)?;
                let dm = dimension(&back, Handle(0x51))?;
                assert!((points[0] - dm.p13.x).abs() < 1e-8 && (points[1] - dm.p13.y).abs() < 1e-8);
                assert_eq!(points[2..], [0.; 4], "{cmd} {action:?} {path}");
                assert_eq!(dm.p14.x == 10., action == Some("undo"));
            }
        }
    }
    Ok(())
}

#[test]
fn genuine_start_and_end_at_zero_follow_their_line() -> TestResult {
    use cadcraft_doc::AssocSnap;
    for snap in [AssocSnap::Start, AssocSnap::End] {
        let mut input = blank_ends();
        if snap == AssocSnap::Start {
            input = input.replace("72\n1\n331\n52", "72\n13\n331\n52").replace(
                &fixture::line("52", "1F", 20.),
                &fixture::line("52", "1F", 20.).replace("10\n0\n20\n20", "10\n10\n20\n20").replace("11\n10\n21\n20", "11\n0\n21\n20"),
            );
        }
        let mut s = from_input(&input)?;
        s.execute("move", &json!({"handles":["50","51","52"],"delta":[-10,-20]}))?;
        for path in OUTPUTS {
            let back = round_trip(&s, path)?;
            let dm = dimension(&back, Handle(0x51))?;
            assert_eq!((dm.p14.x, dm.p14.y), (0., 0.));
            assert_eq!(dm.assoc[0].snap, snap);
            let mut reopened = Session::empty();
            reopened.open_drawing(back, "zero", None);
            reopened.execute("move", &json!({"handles":["52"],"delta":[3,0]}))?;
            check_notice(&reopened, false)?;
            assert_eq!(mixed_points(&round_trip(&reopened, path)?)?, [-10., 0., 3., 0., 3., 0.]);
        }
    }
    Ok(())
}

#[test]
fn a_perpendicular_at_zero_is_a_real_pick() -> TestResult {
    let mut s = from_input(&blank_ends())?;
    s.execute("move", &json!({"handles":["50","51","52"],"delta":[0,-20]}))?;
    for path in OUTPUTS {
        let back = round_trip(&s, path)?;
        assert_eq!(mixed_points(&back)?, [0.; 6]);
        let mut reopened = Session::empty();
        reopened.open_drawing(back, "foot", None);
        reopened.execute("move", &json!({"handles":["50","51","52"],"delta":[7,9]}))?;
        assert_eq!(mixed_points(&round_trip(&reopened, path)?)?, [7., 9., 0., 0., 0., 0.]);
        reopened.execute("move", &json!({"handles":["50"],"delta":[1,0]}))?;
        check_notice(&reopened, true)?;
    }
    Ok(())
}

#[test]
fn a_blank_dependent_without_a_matching_slot_stays_unknown() -> TestResult {
    let input = blank_ends().replacen("72\n1\n331\n52", "72\n13\n331\n52", 1);
    let mut s = from_input(&input)?;
    s.execute("move", &json!({"handles":["52"],"delta":[2,4]}))?;
    s.execute("move", &json!({"handles":["50"],"delta":[0,3]}))?;
    check_notice(&s, false)?;
    for path in OUTPUTS {
        assert_eq!(mixed_points(&round_trip(&s, path)?)?, [0., 20., 0., 0., 12., 24.]);
    }
    s.execute("move", &json!({"handles":["50"],"delta":[1,0]}))?;
    check_notice(&s, true)
}

#[test]
fn a_blank_endpoint_inside_an_insert_uses_its_dimension_origin() -> TestResult {
    for (code, base) in [(13, 20), (1, 10)] {
        let insert = format!("0\nINSERT\n5\n53\n8\n0\n2\nWALL\n10\n0\n20\n{base}\n50\n90\n0\nDIMENSION\n5\n51");
        let input = blank_ends()
            .replace("0\nDIMENSION\n5\n51", &insert)
            .replace("72\n8\n331\n50\n", &format!("72\n{code}\n331\n53\n331\n30\n"))
            .replace("40\n0.0\n10\n0\n20\n20\n30\n0\n75\n1", "40\n0.0\n10\n0\n20\n0\n30\n0\n75\n1");
        let mut s = from_input(&input)?;
        s.execute("rotate", &json!({"handles":["53"],"base":[0,20],"angle":90}))?;
        check_notice(&s, false)?;
        for path in OUTPUTS {
            assert_eq!(mixed_points(&round_trip(&s, path)?)?, [0.; 6]);
        }
        s.execute("move", &json!({"handles":["53"],"delta":[1,0]}))?;
        check_notice(&s, true)?;
    }
    Ok(())
}

// Read the actual output without letting our own ASSOC xdata hide a wrong end.
fn without_xdata(s: &Session, path: &str) -> TestResult<cadcraft_doc::Drawing> {
    cadcraft_io::dwg_worker::allow_in_process();
    let bytes = cadcraft_io::write(s.doc()?, path)?;
    let dxf = if craft_dwg::is_dwg(&bytes) { craft_dwg::decode(&bytes, craft_dwg::Limits::DEFAULT)?.0 } else { bytes };
    let text = String::from_utf8(dxf)?.replace("CADCRAFT", "IGNORED");
    Ok(cadcraft_io::read_dxf(text.as_bytes())?)
}

#[test]
fn a_stored_line_start_moved_to_zero_still_names_the_start() -> TestResult {
    // Some writers use code 1 for a line start with an explicit coordinate.
    let line = fixture::line("52", "1F", 20.);
    let input = fixture::mixed().replace(&line, &line.replace("10\n0\n20\n20", "10\n10\n20\n20").replace("11\n10\n21\n20", "11\n0\n21\n20"));
    for handles in [vec!["52"], vec!["50", "51", "52"]] {
        let mut s = from_input(&input)?;
        s.execute("move", &json!({"handles":handles,"delta":[-10,-20]}))?;
        for path in OUTPUTS {
            let back = without_xdata(&s, path)?;
            let dm = dimension(&back, Handle(0x51))?;
            assert_eq!((dm.p14.x, dm.p14.y), (0., 0.));
            assert_eq!(dm.assoc[0].snap, cadcraft_doc::AssocSnap::Start);
        }
    }
    Ok(())
}

#[test]
fn wblock_counts_a_referenced_definition_once() -> TestResult {
    enable_io();
    let dir = crate::temp_dir::TempDir::new("kept-wblock-insert");
    let input = blank_ends().replace("0\nDIMENSION\n5\n51", "0\nINSERT\n5\n53\n8\n0\n2\nWALL\n10\n0\n20\n15\n0\nDIMENSION\n5\n51");
    for name in OUTPUTS {
        let mut s = from_input(&input)?;
        let path = dir.path_str(name);
        let result = s.execute("-wblock", &json!({"path":path,"handles":["51","53"]}))?;
        let back = cadcraft_io::read(&std::fs::read(&path)?, &path)?;
        assert!(back.block("WALL").is_some_and(|b| b.entities.get(Handle(0x31)).is_some()));
        assert!(back.foreign.dimassocs.is_empty());
        assert!(result["warnings"].to_string().contains("Lost imported links on 2 dimension(s) (DIMASSOC)"));
    }
    Ok(())
}

fn round_trip(s: &Session, path: &str) -> TestResult<cadcraft_doc::Drawing> {
    cadcraft_io::dwg_worker::allow_in_process();
    Ok(cadcraft_io::read(&cadcraft_io::write(s.doc()?, path)?, path)?)
}

fn mixed_points(d: &cadcraft_doc::Drawing) -> TestResult<Vec<f64>> {
    let a = d.foreign.dimassocs.get(&Handle(0x51)).and_then(Option::as_ref).ok_or("lost original record")?;
    Ok(a.body.iter().filter(|t| matches!(t.code, 10 | 20)).map(|t| t.value.parse()).collect::<Result<_, _>>()?)
}

#[test]
fn moved_perpendicular_warns_without_losing_the_pick() -> TestResult {
    for input in variants() {
        let mut s = from_input(&input)?;
        let original = if input == blank_ends() { [0., 20., 0., 0., 0., 0.] } else { [0., 20., 10., 20., 10., 20.] };
        s.execute("move", &json!({"handles":["50"],"delta":[5,0]}))?;
        for path in OUTPUTS {
            let d = round_trip(&s, path)?;
            let Some(cadcraft_doc::EntityKind::Dimension(dm)) = d.entity(Handle(0x51)).map(|e| &e.kind) else {
                return Err("dimension missing".into());
            };
            assert_eq!((dm.p13.x, dm.p13.y, dm.p14.x, dm.p14.y), (0., 20., 10., 20.));
            assert_eq!(mixed_points(&d)?, original);
            let warning = dimassoc_warning(s.doc()?, path).ok_or("no warning after moving line 50")?;
            assert!(warning.contains("not updated") && !warning.contains("Lost imported links"), "{warning}");
        }
    }
    Ok(())
}

#[test]
fn dependent_endpoint_follows_the_editable_end() -> TestResult {
    for input in variants() {
        let mut s = from_input(&input)?;
        s.execute("move", &json!({"handles":["52"],"delta":[5,0]}))?;
        for path in OUTPUTS {
            assert_eq!(mixed_points(&round_trip(&s, path)?)?, [0., 20., 15., 20., 15., 20.], "{path}");
            assert_eq!(dimassoc_warning(s.doc()?, path), None);
        }
        // A sideways move of the last point leaves the foot on the line
        // but breaks perpendicularity. The endpoint itself is still valid.
        s.execute("move", &json!({"handles":["52"],"delta":[0,4]}))?;
        check_notice(&s, true)?;
        for path in OUTPUTS {
            assert_eq!(mixed_points(&round_trip(&s, path)?)?, [0., 20., 15., 24., 15., 24.]);
        }
        s.execute("undo", &json!({}))?;
        check_notice(&s, false)?;
    }
    Ok(())
}

fn copy_without_all_sources(handles: &[&str]) -> TestResult {
    for input in variants() {
        let mut s = from_input(&input)?;
        let original = mixed_points(s.doc()?)?;
        s.execute("copy", &json!({"handles":handles,"delta":[5,0]}))?;
        for path in OUTPUTS {
            assert_eq!(mixed_points(&round_trip(&s, path)?)?, original);
            assert_eq!(dimassoc_warning(s.doc()?, path), None, "{path}");
        }
    }
    Ok(())
}

#[test]
fn copy_dimension_alone_does_not_lose_an_imported_link() -> TestResult {
    copy_without_all_sources(&["51"])
}

#[test]
fn copy_with_only_the_editable_source_does_not_warn() -> TestResult {
    copy_without_all_sources(&["51", "52"])
}

fn from_input(input: &str) -> TestResult<Session> {
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read_dxf(input.as_bytes())?, "picks", None);
    Ok(s)
}

fn check_notice(s: &Session, stale: bool) -> TestResult {
    for path in OUTPUTS {
        let note = dimassoc_warning(s.doc()?, path);
        assert_eq!(note.is_some(), stale, "{path} {note:?}");
        if let Some(note) = note {
            assert!(note.contains("not updated") && !note.contains("Lost imported links"), "{note}");
        }
    }
    Ok(())
}

#[test]
fn perpendicular_can_land_on_the_extension_but_nearest_cannot() -> TestResult {
    // Line 50 spans y=10..30. The saved foot is (0,20) from (10,20).
    for input in variants() {
        let (head, tail) = input.split_once("75\n1\n").ok_or("missing dependent pick")?;
        let (_, end) = tail.split_once("75\n0\n").ok_or("missing end")?;
        let nearest = format!("{}75\n0\n{end}", head.replace("72\n8\n331\n50", "72\n10\n331\n50"));
        for (src, cmd, args, stale) in [
            (&input, "move", json!({"handles":["50"],"delta":[0,-15]}), false),
            (&input, "grip.move", json!({"handle":"50","index":2,"to":[0,15]}), false),
            (&nearest, "grip.move", json!({"handle":"50","index":2,"to":[0,15]}), true),
        ] {
            let mut s = from_input(src)?;
            s.execute(cmd, &args)?;
            for path in OUTPUTS {
                let back = round_trip(&s, path)?;
                let Some(cadcraft_doc::EntityKind::Line(line)) = back.entity(Handle(0x50)).map(|e| &e.kind) else {
                    return Err("missing line".into());
                };
                assert_eq!(line.b.y, 15.);
                assert!(mixed_points(&back)?.starts_with(&[0., 20.]));
            }
            check_notice(&s, stale)?;
            s.execute("move", &json!({"handles":["50"],"delta":[5,0]}))?;
            check_notice(&s, true)?;
        }
    }
    Ok(())
}

#[test]
fn perpendicular_checks_the_saved_foot_on_each_save() -> TestResult {
    for input in variants() {
        let mut s = from_input(&input)?;
        s.execute("move", &json!({"handles":["50"],"delta":[0,3]}))?;
        check_notice(&s, false)?;
        s.execute("rotate", &json!({"handles":["50"],"base":[0,20],"angle":90}))?;
        // The point is still on the line but the segment to its last point is no longer normal.
        check_notice(&s, true)?;
        s.execute("undo", &json!({}))?;
        check_notice(&s, false)?;
        s.execute("redo", &json!({}))?;
        for path in OUTPUTS {
            for _ in 0..2 {
                check_notice(&s, true)?;
                let mut reopened = Session::empty();
                reopened.open_drawing(round_trip(&s, path)?, "reopened", None);
                check_notice(&reopened, false)?;
            }
        }
        s.execute("dimdisassociate", &json!({"handles":["51"]}))?;
        check_notice(&s, false)?;
    }
    Ok(())
}

#[test]
fn a_preexisting_mismatch_is_quiet_until_its_source_changes() -> TestResult {
    for input in variants() {
        let mut s = from_input(&input.replace("10\n0\n20\n10\n30\n0\n11\n0\n21\n30", "10\n5\n20\n10\n30\n0\n11\n5\n21\n30"))?;
        check_notice(&s, false)?;
        s.execute("line", &json!({"points":[[90,90],[100,100]]}))?;
        check_notice(&s, false)?;
        s.execute("move", &json!({"handles":["50"],"delta":[1,0]}))?;
        check_notice(&s, true)?;
    }
    Ok(())
}

#[test]
fn inserted_picks_check_the_transformed_snap() -> TestResult {
    for input in variants() {
        for (code, base, stale) in [(8, 15, false), (2, 15, true), (13, 20, true), (1, 10, true)] {
            let insert = format!("0\nINSERT\n5\n53\n8\n0\n2\nWALL\n10\n0\n20\n{base}\n50\n90\n0\nDIMENSION\n5\n51");
            let input = input.replace("0\nDIMENSION\n5\n51", &insert).replace("72\n8\n331\n50\n", &format!("72\n{code}\n331\n53\n331\n30\n"));
            let mut s = from_input(&input)?;
            s.execute("move", &json!({"handles":["53"],"delta":[0,3]}))?;
            check_notice(&s, stale)?;
            s.execute("move", &json!({"handles":["53"],"delta":[5,0]}))?;
            check_notice(&s, true)?;
        }
    }
    let mut s = from_input(&radial_input(36, "AcDbRadialDimension", 0, true))?;
    s.execute("move", &json!({"handles":["53"],"delta":[5,0]}))?;
    check_notice(&s, true)
}

#[test]
fn a_different_dependent_snap_is_checked_but_never_rebound() -> TestResult {
    for input in variants() {
        for (snap, x) in [(13, 0), (1, 0), (2, 5)] {
            let (head, tail) = input.split_once("75\n1\n").ok_or("missing dependent pick")?;
            let (_, end) = tail.split_once("75\n0\n").ok_or("missing end")?;
            let input = format!("{head}75\n1\n1\nAcDbOsnapPointRef\n72\n{snap}\n331\n52\n73\n0\n91\n0\n40\n1\n10\n{x}\n20\n20\n30\n0\n75\n0\n{end}");
            let mut s = from_input(&input)?;
            check_notice(&s, false)?;
            s.execute("move", &json!({"handles":["52"],"delta":[-2,0]}))?;
            for path in OUTPUTS {
                assert_eq!(mixed_points(&round_trip(&s, path)?)?, [0., 20., f64::from(x), 20., 8., 20.]);
            }
            check_notice(&s, true)?;
        }
    }
    Ok(())
}

#[test]
fn complete_copy_of_a_mismatched_import_does_not_report_a_loss() -> TestResult {
    for input in variants() {
        // The original endpoint was already off its line. Checking the copy
        // drops that attachment, but no imported dimension lost a link.
        let input = input.replace("14\n10\n24\n20", "14\n11\n24\n20");
        let mut s = from_input(&input)?;
        check_notice(&s, false)?;
        s.execute("copy", &json!({"handles":["50","51","52"],"delta":[25,0]}))?;
        assert_eq!(saved(&s)?, (true, vec!["p14".to_owned()]));
        check_notice(&s, false)?;
    }
    Ok(())
}

#[test]
fn copied_dimensions_do_not_mask_a_later_real_loss() -> TestResult {
    for input in variants() {
        for (cmd, args) in [
            ("mirror", json!({"handles":["51"],"p1":[5,0],"p2":[5,1]})),
            ("rotate", json!({"handles":["51"],"base":[0,0],"angle":90,"copy":true})),
            ("scale", json!({"handles":["51"],"base":[0,0],"factor":2,"copy":true})),
            ("arrayrect", json!({"handles":["51"],"rows":2,"cols":2,"rowSpacing":4,"colSpacing":2,"associative":false})),
            ("pasteclip", json!({"at":[50,50]})),
        ] {
            let mut s = from_input(&input)?;
            if cmd == "pasteclip" {
                s.execute("copyclip", &json!({"handles":["51"]}))?;
            }
            s.execute(cmd, &args)?;
            check_notice(&s, false)?;
            assert_eq!(saved(&s)?, (true, vec!["p14".to_owned()]), "{cmd}");
            s.execute("erase", &json!({"handles":["50"]}))?;
            assert_eq!(s.doc()?.lost_dimassocs(), [Handle(0x51)], "{cmd}");
            for path in OUTPUTS {
                assert!(dimassoc_warning(s.doc()?, path).is_some_and(|note| note.contains("Lost imported links on 1")));
            }
        }
    }
    Ok(())
}

/// Read the output again to test persisted state, including the slot of the editable end.
fn saved(s: &Session) -> TestResult<(bool, Vec<String>)> {
    let d = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc()?).as_bytes())?;
    let h = Handle(0x51);
    let Some(cadcraft_doc::EntityKind::Dimension(dm)) = d.entity(h).map(|e| &e.kind) else { return Err("dimension missing".into()) };
    Ok((d.foreign.has_dimassoc(h), dm.assoc.iter().map(|a| a.point.clone()).collect()))
}

#[test]
fn kept_first_pick_and_xdata_second_end_survive_reopen() -> TestResult {
    let end = "1001\nCADCRAFT\n1000\nASSOC\n1002\n{\n1002\n{\n1000\np14\n1005\n52\n1070\n1\n1002\n}\n1002\n}\n";
    let input = fixture::source()
        .replace("0\nDIMENSION\n5\n51", &format!("{}0\nDIMENSION\n5\n51", fixture::line("52", "1F", 20.)))
        .replace("34\n0\n0\nENDSEC", &format!("34\n0\n{end}0\nENDSEC"));
    let mut d = cadcraft_io::read_dxf(input.as_bytes())?;
    let h = Handle(0x51);
    for save in 0..=2 {
        let pick = d.foreign.dimassocs.get(&h).and_then(Option::as_ref).ok_or("missing first pick")?;
        assert!(pick.body.iter().any(|t| t.code == 72 && t.value == "8"));
        let mut sources = std::collections::BTreeSet::from([Handle(0x50)]);
        if save > 0 {
            sources.insert(Handle(0x52));
            assert_eq!(pick.flags, 3);
        }
        assert_eq!(pick.sources, sources);
        let Some(cadcraft_doc::EntityKind::Dimension(dm)) = d.entity(h).map(|e| &e.kind) else { return Err("missing dimension".into()) };
        assert_eq!(
            dm.assoc,
            [cadcraft_doc::DimAssoc { point: "p14".into(), handle: Handle(0x52), snap: cadcraft_doc::AssocSnap::End }],
            "save {save}"
        );
        if save < 2 {
            let text = cadcraft_io::write_dxf(&d);
            // A reader ignoring CADCraft xdata still gets the same second end.
            let standard = cadcraft_io::read_dxf(text.replace("CADCRAFT", "IGNORED").as_bytes())?;
            let Some(cadcraft_doc::EntityKind::Dimension(other)) = standard.entity(h).map(|e| &e.kind) else {
                return Err("missing dimension".into());
            };
            assert_eq!(other.assoc, dm.assoc);
            d = cadcraft_io::read_dxf(text.as_bytes())?;
        }
    }
    let mut s = Session::empty();
    s.open_drawing(d, "reopened", None);
    s.execute("move", &json!({"handles":["52"],"delta":[5,0]}))?;
    let Some(cadcraft_doc::EntityKind::Dimension(dm)) = s.doc()?.entity(h).map(|e| &e.kind) else { return Err("missing dimension".into()) };
    assert_eq!((dm.p13.x, dm.p14.x), (0., 15.));
    assert!(s.doc()?.foreign.has_dimassoc(h));
    Ok(())
}

/// Original variation of the synthetic drawing: measure a circle inside WALL.
fn radial_input(ty: i32, subclass: &str, x: i32, nested: bool) -> String {
    let circle = "0\nCIRCLE\n5\n32\n330\n20\n100\nAcDbEntity\n8\n0\n100\nAcDbCircle\n10\n0\n20\n0\n40\n10\n";
    let insert = "0\nINSERT\n5\n53\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n2\nWALL\n10\n0\n20\n20\n";
    let direct = "0\nCIRCLE\n5\n53\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbCircle\n10\n0\n20\n20\n40\n10\n";
    let source = if nested { fixture::source().replace("0\nENDBLK", &format!("{circle}0\nENDBLK")) } else { fixture::source() };
    source
        .replace(&fixture::line("50", "1F", 20.), if nested { insert } else { direct })
        .replace("330\n51\n90\n1", "330\n51\n90\n2")
        .replace("72\n8\n331\n50", if nested { "72\n3\n331\n53\n331\n32" } else { "72\n3\n331\n53" })
        .replace("10\n10\n20\n22\n", &format!("10\n{x}\n20\n20\n"))
        .replace(
            "70\n33\n3\nStandard\n100\nAcDbAlignedDimension\n13\n0\n23\n20\n33\n0\n14\n10\n24\n20\n34\n0\n",
            &format!("70\n{ty}\n3\nStandard\n100\n{subclass}\n15\n10\n25\n20\n35\n0\n40\n0\n"),
        )
}

#[test]
fn a_single_radial_centre_stays_at_the_moved_centre() -> TestResult {
    // Non-default centre snap (4) keeps the original flag-2 record.
    let input = radial_input(36, "AcDbRadialDimension", 0, false).replace("72\n3\n331\n53", "72\n4\n331\n53");
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read_dxf(input.as_bytes())?, "centre", None);
    s.execute("move", &json!({"handles":["53"],"delta":[5,8]}))?;
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc()?).as_bytes())?;
    let a = back.foreign.dimassocs.get(&Handle(0x51)).and_then(Option::as_ref).ok_or("lost centre")?;
    let xy = a.body.iter().filter(|t| matches!(t.code, 10 | 20)).map(|t| t.value.parse::<f64>()).collect::<Result<Vec<_>, _>>()?;
    assert_eq!(xy, [5., 28.]);
    Ok(())
}

#[test]
fn diameter_centre_and_rim_keep_distinct_coordinates() -> TestResult {
    let input = radial_input(35, "AcDbDiametricDimension", -10, false);
    check_moved_radial(&input, 10, 10, [5., 15.])?;
    // A previous save may already have put the left endpoint in the centre record.
    let stale = input.replace("72\n3\n331\n53", "72\n4\n331\n53").replace("40\n0.0\n10\n0\n20\n20", "40\n0.0\n10\n-10\n20\n20");
    let d = cadcraft_io::read_dxf(stale.as_bytes())?;
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes())?;
    let a = back.foreign.dimassocs.get(&Handle(0x51)).and_then(Option::as_ref).ok_or("lost centre")?;
    assert_eq!(a.body.iter().find(|t| t.code == 10).ok_or("missing x")?.value.parse::<f64>()?, 0.);
    Ok(())
}

#[test]
fn moving_only_the_circle_updates_the_kept_radial_points() -> TestResult {
    let radius = radial_input(36, "AcDbRadialDimension", 0, false);
    check_moved_radial(&radius, 10, 10, [5., 15.])?;
    // The left end of a diameter is a rim pick, not a centre snap.
    let diameter = radial_input(35, "AcDbDiametricDimension", -10, false)
        .replace("72\n3\n331\n53", "72\n10\n331\n53")
        .replace("40\n0.0\n10\n0\n20\n20", "40\n3.141592653589793\n10\n-10\n20\n20");
    check_moved_radial(&diameter, 3, 0, [-5., 5.])
}

fn check_moved_radial(input: &str, second_snap: i32, second_x: i32, expected_x: [f64; 2]) -> TestResult {
    use cadcraft_engine::cmd::file::dimassoc_warning;
    let h = Handle(0x51);
    let second = format!("1\nAcDbOsnapPointRef\n72\n{second_snap}\n331\n53\n73\n0\n91\n0\n40\n0\n10\n{second_x}\n20\n20\n30\n0\n75\n0\n");
    let input = input.replace("330\n51\n90\n2", "330\n51\n90\n3").replace("75\n0\n0\nENDSEC", &format!("75\n0\n{second}0\nENDSEC"));
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read_dxf(input.as_bytes())?, "radial", None);
    assert_eq!(saved(&s)?, (true, vec!["defpt".into(), "p15".into()]));
    s.execute("move", &json!({"handles":["53"],"delta":[5,8]}))?;
    let d = s.doc()?;
    assert!(dimassoc_warning(d, "out.dxf").is_none());
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes())?;
    let a = back.foreign.dimassocs.get(&h).and_then(Option::as_ref).ok_or("lost radial picks")?;
    for (code, expected) in [(10, expected_x), (20, [28., 28.]), (30, [0., 0.])] {
        let actual = a.body.iter().filter(|t| t.code == code).map(|t| t.value.parse::<f64>()).collect::<Result<Vec<_>, _>>()?;
        assert_eq!(actual, expected);
    }
    check_radial_edits(&back)
}

fn check_radial_edits(original: &cadcraft_doc::Drawing) -> TestResult {
    use cadcraft_engine::cmd::file::dimassoc_warning;
    let h = Handle(0x51);
    assert!(original.foreign.has_dimassoc(h));
    for field in ["text", "defpt", "p15"] {
        let mut d = original.clone();
        d.modify_entity(h, |e| {
            if let cadcraft_doc::EntityKind::Dimension(dm) = &mut e.kind {
                match field {
                    "defpt" => dm.defpt.x += 3.,
                    "p15" => dm.p15.x += 3.,
                    _ => {
                        dm.user_text_pos = true;
                        dm.text_mid.x += 3.;
                    }
                }
            }
        })?;
        let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes())?;
        let warns = dimassoc_warning(&d, "out.dxf").is_some();
        assert_eq!((back.foreign.has_dimassoc(h), warns), (field == "text", field != "text"), "{field}");
    }
    Ok(())
}

#[test]
fn radius_checks_center_and_rim_but_not_text() -> TestResult {
    check_radial_edits(&cadcraft_io::read_dxf(radial_input(36, "AcDbRadialDimension", 0, true).as_bytes())?)
}

#[test]
fn diameter_checks_both_ends_but_not_text() -> TestResult {
    check_radial_edits(&cadcraft_io::read_dxf(radial_input(35, "AcDbDiametricDimension", -10, true).as_bytes())?)
}

#[test]
fn disassociate_counts_a_loss_marker_once() -> TestResult {
    let mut s = mixed()?;
    s.execute("erase", &json!({"handles":["50","52"]}))?;
    assert_eq!(saved(&s)?, (false, vec![]));
    assert_eq!(s.doc()?.lost_dimassocs(), [Handle(0x51)]);
    for expected in [1, 0] {
        let result = s.execute("dimdisassociate", &json!({"handles":["51"]}))?;
        assert!(s.doc()?.lost_dimassocs().is_empty());
        assert_eq!(result["disassociated"], expected);
    }
    Ok(())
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
            check_notice(&s, false)?;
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
    for input in variants() {
        for complete in [true, false] {
            let mut s = from_input(&input)?;
            let mut handles = vec!["51", "52"];
            if complete {
                handles.push("50");
            }
            let r = s.execute("mirror", &json!({"handles":handles,"p1":[5,0],"p2":[5,1]}))?;
            let copy = |i: usize| r["handles"][i].as_str().and_then(Handle::parse_hex).ok_or("missing copy");
            check_notice(&s, false)?;
            for path in OUTPUTS {
                let back = round_trip(&s, path)?;
                let dim = copy(0)?;
                let Some(cadcraft_doc::EntityKind::Dimension(dm)) = back.entity(dim).map(|e| &e.kind) else { return Err("dimension missing".into()) };
                assert_eq!(dm.assoc.iter().map(|a| a.handle).collect::<Vec<_>>(), [copy(1)?]);
                assert_eq!(back.foreign.has_dimassoc(dim), complete);
                if let Some(Some(a)) = back.foreign.dimassocs.get(&dim) {
                    assert_eq!(a.sources, [copy(1)?, copy(2)?].into());
                    if input == blank_ends() {
                        let points =
                            a.body.iter().filter(|t| matches!(t.code, 10 | 20)).map(|t| t.value.parse::<f64>()).collect::<Result<Vec<_>, _>>()?;
                        assert_eq!(points, [10., 20., 0., 0., 0., 0.]);
                    }
                }
                assert!(back.foreign.has_dimassoc(Handle(0x51)));
            }
        }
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

fn enable_io() {
    use cadcraft_engine::cmd::file::{IoHooks, set_io};
    cadcraft_io::dwg_worker::allow_in_process();
    set_io(IoHooks {
        read: |bytes, name| cadcraft_io::read(bytes, name).map_err(|e| e.to_string()),
        write: |drawing, name| cadcraft_io::write(drawing, name).map_err(|e| e.to_string()),
        plot: None,
    });
}

#[test]
fn stale_and_lost_are_reported_separately_on_output() -> TestResult {
    for input in variants() {
        enable_io();
        let mut s = from_input(&input)?;
        let copies = s.execute("copy", &json!({"handles":["50","51","52"],"delta":[25,0]}))?;
        s.execute("move", &json!({"handles":["50"],"delta":[5,0]}))?;
        s.execute("erase", &json!({"handles":[copies["handles"][0]]}))?;
        assert_eq!(dimassoc_warning(s.doc()?, "out.png"), None);
        for format in ["dxf", "dwg"] {
            for cmd in ["document.bytes", "export"] {
                let result = s.execute(cmd, &json!({"format":format}))?;
                let notes = result["warnings"].to_string();
                assert_eq!(notes.matches("Lost imported links on 1").count(), 1, "{cmd} {format} {notes}");
                assert_eq!(notes.matches("1 dimension was not updated").count(), 1, "{cmd} {format} {notes}");
            }
        }
    }
    Ok(())
}

#[test]
fn document_bytes_reports_invalidated_paths_but_not_deliberate_detach() -> TestResult {
    for input in variants() {
        enable_io();
        let mut s = from_input(&input)?;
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
    }
    Ok(())
}
