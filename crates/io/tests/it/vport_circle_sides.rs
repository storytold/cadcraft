//! Group 72 of the `*Active` VPORT records ("Circle sides" in the DXF Reference, VPORT) survives
//! opening and saving as DXF and as DWG. A drawing that stores none, or one that is not a 16-bit
//! integer (the type of groups 60-79, DXF Reference, Group Code Value Types), is written without
//! it, as before.

use cadcraft_doc::{Drawing, HVal};
use cadcraft_io::{read_dxf, write_dxf};

/// Where the value is kept with the drawing.
const KEY: &str = "CADCRAFT_VPORT_CIRCLE_SIDES";

/// The group 72 of each `*ACTIVE` VPORT record in DXF text, in order (`None`: the record has no
/// 72, or one that is not a number).
fn active_circle_sides(text: &str) -> Vec<Option<i64>> {
    circle_sides_of(text, "*ACTIVE")
}

/// The group 72 of each VPORT record named `name` (any case) in DXF text, in order.
fn circle_sides_of(text: &str, name: &str) -> Vec<Option<i64>> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out = Vec::new();
    let mut record: Option<Vec<(&str, &str)>> = None;
    let mut finish = |r: Option<Vec<(&str, &str)>>| {
        if let Some(r) = r.filter(|r| r.iter().any(|(c, v)| *c == "2" && v.eq_ignore_ascii_case(name))) {
            out.push(r.iter().find(|(c, _)| *c == "72").and_then(|(_, v)| v.parse().ok()));
        }
    };
    for pair in lines.chunks(2) {
        let [code, value] = pair else { break };
        if *code == "0" {
            finish(record.take());
            record = (*value == "VPORT").then(Vec::new);
        } else if let Some(r) = record.as_mut() {
            r.push((*code, *value));
        }
    }
    finish(record);
    out
}

/// A DXF whose VPORT table holds `records`, each `(name, group 72)` a usable tile, tiles side by
/// side in pairs.
fn vport_dxf(records: &[(&str, Option<&str>)]) -> String {
    let mut tags: Vec<(i32, String)> = vec![(0, "SECTION".into()), (2, "TABLES".into()), (0, "TABLE".into()), (2, "VPORT".into())];
    for (i, (name, sides)) in records.iter().enumerate() {
        let x0 = if i % 2 == 0 { "0" } else { "0.5" };
        let x1 = if i % 2 == 0 { "0.5" } else { "1" };
        for (c, v) in [(0, "VPORT"), (2, name), (70, "0"), (10, x0), (20, "0"), (11, x1), (21, "1"), (12, "3"), (22, "4"), (40, "9"), (41, "1.5")] {
            tags.push((c, v.to_string()));
        }
        if let Some(v) = sides {
            tags.push((72, v.to_string()));
        }
    }
    tags.extend([(0, "ENDTAB".into()), (0, "ENDSEC".into()), (0, "EOF".into())]);
    tags.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect()
}

/// The value the first `*ACTIVE` record holds is written back on every `*ACTIVE` record, and again
/// after a second save; it was read and dropped, so the file came back without it.
#[test]
fn circle_sides_of_the_active_vport_are_written_back() {
    for sides in ["2500", "1", "0", "-7", "32767", "-32768"] {
        let d = read_dxf(vport_dxf(&[("*ACTIVE", Some(sides)), ("*ACTIVE", Some(sides))]).as_bytes()).expect("read");
        let want: i64 = sides.parse().expect("a number");
        let text = write_dxf(&d);
        let written = active_circle_sides(&text);
        assert_eq!(written.len(), 2, "both tiles are written: {written:?}");
        assert!(written.iter().all(|v| *v == Some(want)), "{sides}: {written:?}");
        let again = write_dxf(&read_dxf(text.as_bytes()).expect("reopen"));
        assert!(active_circle_sides(&again).iter().all(|v| *v == Some(want)), "{sides}: second save");
    }
    // Only the first `*ACTIVE` record's value is kept: a later one neither replaces it nor stands
    // in for a first record that has none.
    for (first, second, want) in [(Some("1"), Some("2"), Some(1)), (None, Some("2"), None)] {
        let text = write_dxf(&read_dxf(vport_dxf(&[("*Active", first), ("*ACTIVE", second)]).as_bytes()).expect("read"));
        assert_eq!(active_circle_sides(&text), [want, want], "{first:?}, {second:?}");
    }
    // An untiled drawing: its lone `*ACTIVE` record. A saved configuration that has none does
    // not get the shown one's.
    let d = read_dxf(vport_dxf(&[("*ACTIVE", Some("2500")), ("Saved", None), ("Saved", None)]).as_bytes()).expect("read");
    let text = write_dxf(&d);
    assert_eq!(active_circle_sides(&text), [Some(2500)]);
    assert_eq!(circle_sides_of(&text, "Saved"), [None, None]);
}

/// A drawing with no value, or one that is not a 16-bit integer (from a file or set on the
/// drawing), is written with no group 72, never the bad value.
#[test]
fn missing_or_unusable_circle_sides_are_not_written() {
    let none = |text: &str| {
        let written = active_circle_sides(text);
        !written.is_empty() && written.iter().all(Option::is_none)
    };
    let new = write_dxf(&Drawing::new_metric());
    assert!(none(&new), "a new drawing: {:?}", active_circle_sides(&new));
    for sides in [None, Some("32768"), Some("-32769"), Some("99999999999")] {
        let text = write_dxf(&read_dxf(vport_dxf(&[("*ACTIVE", sides)]).as_bytes()).expect("read"));
        assert!(none(&text), "{sides:?}: {:?}", active_circle_sides(&text));
    }
    for bad in [HVal::Int(32_768), HVal::Int(i64::MIN), HVal::Real(f64::NAN), HVal::Real(1e300), HVal::Str("many".into())] {
        let mut d = Drawing::new_metric();
        d.header.set(KEY, bad.clone());
        let text = write_dxf(&d);
        assert!(none(&text), "{bad:?}: {:?}", active_circle_sides(&text));
    }
}

/// Saved as DWG and reopened, the drawing keeps the value: the DWG is written from the same VPORT
/// records, and a DWG is read through the DXF its decoder gives, by the same reader.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn circle_sides_survive_a_dwg_round_trip() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = read_dxf(vport_dxf(&[("*ACTIVE", Some("2500"))]).as_bytes()).expect("read");
    let dwg = cadcraft_io::write(&d, "x.dwg").expect("write DWG");
    let back = cadcraft_io::read(&dwg, "x.dwg").expect("read DWG");
    assert_eq!(active_circle_sides(&write_dxf(&back)), [Some(2500)]);
}
