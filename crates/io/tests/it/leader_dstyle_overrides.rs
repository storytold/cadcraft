//! A LEADER's own dimension-style overrides (its `ACAD` DSTYLE xdata, as on a DIMENSION) are
//! read into the leader, survive a save and are written once; other `ACAD` data on the leader
//! is kept beside them (#3721).

use cadcraft_color::Color;
use cadcraft_doc::{Common, DimStyle, Drawing, EntityKind, Leader, RawTag, Space};
use cadcraft_geom::Vec3;
use cadcraft_io::{SaveOptions, Version, read, read_dxf, write_dxf, write_with};

/// Shorthand for a test's fallible result.
type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The name of the dimension style the leaders under test use: one with a large arrow.
const STYLE: &str = "BIG";

/// A leader along x with style [`STYLE`] and the given overrides.
fn leader(overrides: serde_json::Value) -> EntityKind {
    EntityKind::Leader(Leader {
        vertices: vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)],
        arrow: true,
        spline: false,
        style: STYLE.into(),
        overrides: overrides.as_object().cloned().unwrap_or_default(),
    })
}

/// A drawing with style [`STYLE`] (a large arrow), a second style that names the `_ArchTick`
/// arrowhead (so a saved file has that block record) and one leader with `overrides`.
fn drawing(overrides: serde_json::Value) -> TestResult<Drawing> {
    let mut d = Drawing::new_metric();
    d.dim_styles.push(DimStyle { name: STYLE.into(), arrow_size: 120.0, ..DimStyle::default() });
    d.dim_styles.push(DimStyle { name: "Ticks".into(), leader_arrow_block: "_ArchTick".into(), ..DimStyle::default() });
    d.add(&Space::Model, Common::default(), leader(overrides))?;
    Ok(d)
}

/// The groups of a DXF text as (code, value) pairs, both trimmed.
fn groups(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().collect();
    lines.as_chunks::<2>().0.iter().map(|[code, value]| (code.trim().to_string(), value.trim().to_string())).collect()
}

/// DXF text of (code, value) pairs.
fn text_of(groups: &[(String, String)]) -> String {
    groups.iter().map(|(code, value)| format!("{code}\n{value}\n")).collect()
}

/// Where the first LEADER record's groups lie in `groups`: from its `0` group up to the next one.
fn leader_record(groups: &[(String, String)]) -> TestResult<std::ops::Range<usize>> {
    let start = groups.iter().position(|(code, value)| code == "0" && value == "LEADER").ok_or("no LEADER record")?;
    let len = groups[start + 1..].iter().position(|(code, _)| code == "0").ok_or("LEADER record is not closed")?;
    Ok(start..start + 1 + len)
}

/// The handle of the BLOCK_RECORD named `name` (any case) in a DXF's groups.
fn block_record_handle(groups: &[(String, String)], name: &str) -> TestResult<String> {
    let mut handle = None;
    let mut inside = false;
    for (code, value) in groups {
        match code.as_str() {
            "0" => {
                inside = value == "BLOCK_RECORD";
                handle = None;
            }
            "5" if inside => handle = Some(value.clone()),
            "2" if inside && value.eq_ignore_ascii_case(name) => return handle.ok_or_else(|| "BLOCK_RECORD without a handle".into()),
            _ => {}
        }
    }
    Err(format!("no BLOCK_RECORD {name}").into())
}

/// (code, value) pairs from string literals.
fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(code, value)| (code.to_string(), value.to_string())).collect()
}

/// A DSTYLE list as another program writes it on a leader: DIMASZ (41) 1.5, DIMCLRD (176) red
/// and DIMLDRBLK (341) as the handle `tick` of a BLOCK_RECORD.
fn dstyle(tick: &str) -> Vec<(String, String)> {
    pairs(&[
        ("1000", "DSTYLE"),
        ("1002", "{"),
        ("1070", "41"),
        ("1040", "1.5"),
        ("1070", "176"),
        ("1070", "1"),
        ("1070", "341"),
        ("1005", tick),
        ("1002", "}"),
    ])
}

/// A saved drawing whose leader (no overrides of ours) got the `ACAD` xdata `acad` builds from
/// the `_ArchTick` block record's handle, appended to its record as another program writes it.
fn dxf_with_leader_xdata(acad: impl Fn(&str) -> Vec<(String, String)>) -> TestResult<String> {
    let mut g = groups(&write_dxf(&drawing(serde_json::json!({}))?));
    let tick = block_record_handle(&g, "_ArchTick")?;
    let at = leader_record(&g)?.end;
    let mut run = pairs(&[("1001", "ACAD")]);
    run.extend(acad(&tick));
    g.splice(at..at, run);
    Ok(text_of(&g))
}

/// The drawing's one leader and its entity.
fn the_leader(d: &Drawing) -> TestResult<(&cadcraft_doc::Entity, &Leader)> {
    d.model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Leader(l) => Some((e.as_ref(), l)),
            _ => None,
        })
        .ok_or_else(|| "no leader".into())
}

/// The style a leader of `d` draws with: its dimension style with its overrides applied.
fn drawn_style(d: &Drawing) -> TestResult<DimStyle> {
    let (_, l) = the_leader(d)?;
    Ok(d.dim_style(&l.style).ok_or("the leader's style is missing")?.with_overrides(&l.overrides))
}

/// How many groups of the first LEADER record of DXF `text` are the pair (`code`, `value`).
fn count_in_leader(text: &str, code: &str, value: &str) -> TestResult<usize> {
    let g = groups(text);
    let rec = leader_record(&g)?;
    Ok(g[rec].iter().filter(|(c, v)| c == code && v == value).count())
}

/// Whether kept xdata holds a string group with `value`.
fn has_string(xdata: &[RawTag], value: &str) -> bool {
    xdata.iter().any(|t| t.code == 1000 && t.value.trim() == value)
}

/// A LEADER's DSTYLE list under `ACAD` is read into the leader's overrides and is not kept as
/// raw xdata beside them.
#[test]
fn a_leaders_dstyle_overrides_are_read() -> TestResult {
    let d = read_dxf(dxf_with_leader_xdata(dstyle)?.as_bytes())?;
    let (e, l) = the_leader(&d)?;
    assert!(!l.overrides.is_empty(), "the leader's DSTYLE list is read into its overrides");
    let style = d.dim_style(STYLE).ok_or("style missing")?;
    let drawn = drawn_style(&d)?;
    assert!(drawn.arrow_size < style.arrow_size, "DIMASZ override: {} < {}", drawn.arrow_size, style.arrow_size);
    assert!((drawn.arrow_size - 1.5).abs() < 1e-12, "the arrow size the file gives: {}", drawn.arrow_size);
    assert_eq!(drawn.dim_line_color, Color::Index(1), "DIMCLRD override");
    assert_ne!(drawn.dim_line_color, style.dim_line_color);
    assert!(drawn.leader_arrow_block.eq_ignore_ascii_case("_ArchTick"), "DIMLDRBLK by handle: {:?}", drawn.leader_arrow_block);
    // Modelled, so not also kept as the leader's raw xdata.
    assert!(!has_string(&e.common.xdata, "DSTYLE"), "{:?}", e.common.xdata);
    Ok(())
}

/// A save writes the leader's overrides as one DSTYLE list in one `ACAD` run, and a reopen
/// reads the same overrides.
#[test]
fn a_leaders_overrides_survive_a_save_and_are_written_once() -> TestResult {
    let first = read_dxf(dxf_with_leader_xdata(dstyle)?.as_bytes())?;
    let saved = write_dxf(&first);
    assert_eq!(count_in_leader(&saved, "1000", "DSTYLE")?, 1, "one DSTYLE list on the saved leader");
    assert_eq!(count_in_leader(&saved, "1001", "ACAD")?, 1, "in one ACAD run");
    let second = read_dxf(saved.as_bytes())?;
    assert_eq!(drawn_style(&second)?, drawn_style(&first)?, "the leader draws the same after a save and reopen");
    assert_ne!(drawn_style(&second)?, *second.dim_style(STYLE).ok_or("style missing")?, "and not as its bare style");
    // A second save writes the same record: nothing piles up.
    let again = write_dxf(&second);
    assert_eq!(count_in_leader(&again, "1000", "DSTYLE")?, 1);
    assert_eq!(count_in_leader(&again, "1001", "ACAD")?, 1);
    Ok(())
}

/// Overrides set on a leader in the model are written and read back in every DXF version,
/// ASCII and binary.
#[test]
fn overrides_set_in_the_model_are_written_and_read_back() -> TestResult {
    let overrides = serde_json::json!({
        "arrowSize": 1.5,
        "scale": 2.0,
        "dimLineColor": serde_json::to_value(Color::Index(3))?,
        "leaderArrowBlock": "_DotSmall",
    });
    // No dimension style names this arrowhead: the file gets its block record for the leader.
    let d = drawing(overrides)?;
    let want = drawn_style(&d)?;
    let saved = write_dxf(&d);
    assert_eq!(count_in_leader(&saved, "1000", "DSTYLE")?, 1);
    assert_eq!(drawn_style(&read_dxf(saved.as_bytes())?)?, want);
    // Every DXF version and both encodings carry them.
    for version in Version::ALL {
        for binary in [false, true] {
            let bytes = write_with(&d, "leader.dxf", &SaveOptions { version: Some(version), binary })?;
            assert_eq!(drawn_style(&read(&bytes, "leader.dxf")?)?, want, "{version:?} binary={binary}");
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
/// Overrides set on a leader in the model come back from every DWG version.
#[test]
fn overrides_set_in_the_model_survive_dwg() -> TestResult {
    cadcraft_io::dwg_worker::allow_in_process();
    let overrides = serde_json::json!({
        "arrowSize": 1.5,
        "scale": 2.0,
        "dimLineColor": serde_json::to_value(Color::Index(3))?,
        "leaderArrowBlock": "_DotSmall",
    });
    let d = drawing(overrides)?;
    // The values the leader draws with: the ones its overrides set, not its whole style (other
    // variables of a style have their own DWG limits).
    let drawn = |d: &Drawing| -> TestResult<(f64, f64, Color, String)> {
        let st = drawn_style(d)?;
        Ok((st.arrow_size, st.scale, st.dim_line_color, st.leader_arrow_block.to_ascii_uppercase()))
    };
    let want = drawn(&d)?;
    for version in Version::ALL {
        let bytes = write_with(&d, "leader.dwg", &SaveOptions { version: Some(version), binary: false })?;
        let back = read(&bytes, "leader.dwg")?;
        assert_eq!(drawn(&back)?, want, "{version:?}");
        let bare = back.dim_style(STYLE).ok_or("style missing")?;
        assert!(drawn(&back)?.0 < bare.arrow_size, "{version:?}: the override, not the style's arrow size");
    }
    Ok(())
}

/// Other `ACAD` xdata on a leader is kept beside its overrides, and a leader whose `ACAD` run
/// has no DSTYLE list keeps the whole run.
#[test]
fn other_acad_xdata_on_a_leader_round_trips_beside_its_overrides() -> TestResult {
    // Another list before the DSTYLE list and a loose string after it, in the same ACAD run.
    let mixed = |tick: &str| {
        let mut run = pairs(&[("1000", "REVISION"), ("1002", "{"), ("1070", "7"), ("1002", "}")]);
        run.extend(dstyle(tick));
        run.extend(pairs(&[("1000", "CHECKED")]));
        run
    };
    let first = read_dxf(dxf_with_leader_xdata(mixed)?.as_bytes())?;
    let (e, _) = the_leader(&first)?;
    let kept = e.common.xdata.clone();
    assert!(has_string(&kept, "REVISION") && has_string(&kept, "CHECKED"), "the other ACAD data is kept: {kept:?}");
    assert!(!has_string(&kept, "DSTYLE"), "the DSTYLE list is modelled, not kept: {kept:?}");
    let saved = write_dxf(&first);
    for (value, what) in [("DSTYLE", "the overrides"), ("REVISION", "the other list"), ("CHECKED", "the loose string")] {
        assert_eq!(count_in_leader(&saved, "1000", value)?, 1, "{what} once");
    }
    assert_eq!(count_in_leader(&saved, "1001", "ACAD")?, 1, "all in one ACAD run");
    let second = read_dxf(saved.as_bytes())?;
    let (e, _) = the_leader(&second)?;
    assert_eq!(e.common.xdata, kept, "the kept ACAD data is unchanged by a save and reopen");
    assert_eq!(drawn_style(&second)?, drawn_style(&first)?);

    // A leader whose ACAD run has no DSTYLE list keeps the whole run, and gets no overrides.
    let plain = |_: &str| pairs(&[("1000", "REVISION"), ("1002", "{"), ("1070", "7"), ("1002", "}")]);
    let first = read_dxf(dxf_with_leader_xdata(plain)?.as_bytes())?;
    let (e, l) = the_leader(&first)?;
    assert!(l.overrides.is_empty());
    let kept = e.common.xdata.clone();
    assert!(has_string(&kept, "REVISION"));
    let saved = write_dxf(&first);
    assert_eq!(count_in_leader(&saved, "1000", "DSTYLE")?, 0);
    assert_eq!(count_in_leader(&saved, "1001", "ACAD")?, 1);
    let second = read_dxf(saved.as_bytes())?;
    assert_eq!(the_leader(&second)?.0.common.xdata, kept);
    Ok(())
}

/// A string that only reads "DSTYLE" before the leader's real DSTYLE list does not hide the
/// list: the overrides are read, the list is not kept raw beside them, and a save writes one
/// list (not a second one from the kept data) with the loose string still there.
#[test]
fn a_loose_dstyle_string_before_the_list_does_not_hide_it() -> TestResult {
    let loose_first = |tick: &str| {
        let mut run = pairs(&[("1000", "DSTYLE"), ("1070", "7")]);
        run.extend(dstyle(tick));
        run
    };
    let first = read_dxf(dxf_with_leader_xdata(loose_first)?.as_bytes())?;
    let (e, l) = the_leader(&first)?;
    assert!(!l.overrides.is_empty(), "the list after the loose string is read into the overrides");
    assert!((drawn_style(&first)?.arrow_size - 1.5).abs() < 1e-12);
    let kept = e.common.xdata.clone();
    assert!(has_string(&kept, "DSTYLE"), "the loose string is kept: {kept:?}");
    assert!(!kept.iter().any(|t| t.code == 1002), "the list is modelled, not kept: {kept:?}");
    let saved = write_dxf(&first);
    assert_eq!(count_in_leader(&saved, "1002", "{")?, 1, "one list on the saved leader");
    assert_eq!(count_in_leader(&saved, "1000", "DSTYLE")?, 2, "its name and the loose string");
    assert_eq!(count_in_leader(&saved, "1001", "ACAD")?, 1);
    let second = read_dxf(saved.as_bytes())?;
    assert_eq!(the_leader(&second)?.0.common.xdata, kept, "the kept data is unchanged by a save and reopen");
    assert_eq!(drawn_style(&second)?, drawn_style(&first)?);
    Ok(())
}

/// The kept `ACAD` groups of `xdata` after the `1001` group, each with how many braces are open
/// around it.
fn acad_depths(xdata: &[RawTag]) -> Vec<(i32, String, usize)> {
    let mut depth = 0usize;
    let mut out = Vec::new();
    for t in xdata.iter().filter(|t| t.code != 1001) {
        let value = t.value.trim().to_string();
        if t.code == 1002 && value == "}" {
            depth = depth.saturating_sub(1);
        }
        out.push((t.code, value.clone(), depth));
        if t.code == 1002 && value == "{" {
            depth += 1;
        }
    }
    out
}

/// Other `ACAD` data in an outer group around the leader's DSTYLE list keeps its nesting: a
/// loose "DSTYLE" string before the list and a group after it both stay inside the outer group,
/// through a save and a reopen.
#[test]
fn other_acad_xdata_around_the_list_keeps_its_nesting() -> TestResult {
    let nested = |tick: &str| {
        let mut run = pairs(&[("1002", "{"), ("1000", "DSTYLE")]);
        run.extend(dstyle(tick));
        run.extend(pairs(&[("1002", "{"), ("1000", "KEEP"), ("1002", "}"), ("1002", "}"), ("1000", "AFTER")]));
        run
    };
    let first = read_dxf(dxf_with_leader_xdata(nested)?.as_bytes())?;
    let (e, l) = the_leader(&first)?;
    assert!(!l.overrides.is_empty(), "the list inside the outer group is read into the overrides");
    let kept = e.common.xdata.clone();
    let depths = acad_depths(&kept);
    let depth_of = |value: &str| depths.iter().find(|(code, v, _)| *code == 1000 && v == value).map(|(_, _, d)| *d);
    assert_eq!(depth_of("DSTYLE"), Some(1), "the loose string is still inside the outer group: {kept:?}");
    assert_eq!(depth_of("KEEP"), Some(2), "the inner group is still inside the outer group: {kept:?}");
    assert_eq!(depth_of("AFTER"), Some(0), "what stood after the outer group is still after it: {kept:?}");
    assert_eq!(depths.iter().filter(|(code, _, _)| *code == 1002).count(), 4, "only the list's braces went: {kept:?}");
    let saved = write_dxf(&first);
    assert_eq!(count_in_leader(&saved, "1000", "DSTYLE")?, 2, "the written list's name and the loose string");
    assert_eq!(count_in_leader(&saved, "1001", "ACAD")?, 1);
    let second = read_dxf(saved.as_bytes())?;
    assert_eq!(the_leader(&second)?.0.common.xdata, kept, "the kept data is unchanged by a save and reopen");
    assert_eq!(drawn_style(&second)?, drawn_style(&first)?);
    Ok(())
}
