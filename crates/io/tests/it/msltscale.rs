//! MSLTSCALE: with it on, model space drawn on its own scales linetypes by the current annotation
//! scale. AutoCAD keeps it in the named object dictionary's `AcDbVariableDictionary` (a
//! DICTIONARYVAR, as for CANNOSCALE), not in the header: it is read from there, and a value changed
//! since is saved there.
//!
//! The fixture is synthetic: a metric drawing at 1:50 with one DASHED line (0.5 on, 0.25 off) and
//! the variable dictionary holding MSLTSCALE.

use cadcraft_doc::{Drawing, Space};
use cadcraft_render::{Kind, Options, build};

const FIXTURE: &str = "
0 SECTION
2 HEADER
9 $ACADVER
1 AC1032
9 $MEASUREMENT
70 1
9 $CANNOSCALE
1 1:50
0 ENDSEC
0 SECTION
2 TABLES
0 TABLE
2 LTYPE
70 1
0 LTYPE
2 DASHED
70 0
3 Dashed
72 65
73 2
40 0.75
49 0.5
74 0
49 -0.25
74 0
0 ENDTAB
0 ENDSEC
0 SECTION
2 ENTITIES
0 LINE
5 30
8 0
6 DASHED
10 0
20 0
30 0
11 1000
21 0
31 0
0 ENDSEC
0 SECTION
2 OBJECTS
0 DICTIONARY
5 C
330 0
100 AcDbDictionary
3 AcDbVariableDictionary
350 60
0 DICTIONARY
5 60
330 C
100 AcDbDictionary
3 MSLTSCALE
350 61
0 DICTIONARYVAR
5 61
330 60
100 DictionaryVariables
280 0
1 MSLTSCALE_VALUE
0 ENDSEC
0 EOF
";

/// The fixture with MSLTSCALE `value`, or without the variable dictionary's entry.
fn drawing(value: Option<&str>) -> Drawing {
    let src = match value {
        Some(v) => FIXTURE.replace("MSLTSCALE_VALUE", v),
        None => FIXTURE.replace("3 MSLTSCALE\n350 61\n", "").replace("1 MSLTSCALE_VALUE", "1 1"),
    };
    read(&src)
}

/// The drawing of a DXF written one "code value" pair a line.
fn read(src: &str) -> Drawing {
    let text: String = src
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (code, value) = l.split_once(' ').unwrap_or((l, ""));
            format!("{code}\n{value}\n")
        })
        .collect();
    cadcraft_io::read_dxf(text.as_bytes()).unwrap()
}

/// The fixture as a file holds it that says nothing of MSLTSCALE but has a current annotation scale.
fn with_scale_only() -> Drawing {
    let mut d = drawing(Some("1"));
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    let rename = |tags: &mut Vec<cadcraft_doc::RawTag>, from: &str, to: &str| {
        tags.iter_mut().filter(|t| t.value == from).for_each(|t| t.value = to.into());
    };
    for o in &mut f.objects {
        rename(&mut o.tags, "MSLTSCALE", "CANNOSCALE");
        if o.kind == "DICTIONARYVAR" {
            rename(&mut o.tags, "1", "1:50");
        }
    }
    cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap()
}

/// The longest dash model space draws.
fn longest_dash(d: &Drawing) -> f64 {
    let l = build(d, &Space::Model, &Options::default());
    l.prims.iter().filter(|p| p.kind == Kind::Polyline).map(|p| l.points(p).windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).fold(0.0, f64::max)
}

#[test]
fn msltscale_from_the_variable_dictionary_scales_model_space_linetypes() {
    let on = drawing(Some("1"));
    assert_eq!(on.header.i64("MSLTSCALE", 0), 1);
    // 0.5 at 1:50: dashes 25 long.
    let dash = longest_dash(&on);
    assert!((dash - 25.0).abs() < 1e-6, "dash {dash}");
    // A save keeps it (the variable dictionary goes back as read).
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&on).as_bytes()).unwrap();
    assert_eq!(back.header.i64("MSLTSCALE", 0), 1, "after a save");
    // Off, or not in the file: the pattern as defined.
    for d in [drawing(Some("0")), drawing(None)] {
        let dash = longest_dash(&d);
        assert!((dash - 0.5).abs() < 1e-6, "dash {dash}");
    }
}

/// A file with a current annotation scale and no MSLTSCALE is taken to mean its initial value, 1
/// (an assumption, see `dxf_msltscale::said`).
#[test]
fn a_file_with_an_annotation_scale_and_no_msltscale_means_1() {
    let d = with_scale_only();
    assert_eq!((d.header.str("CANNOSCALE", "").as_str(), d.header.i64("MSLTSCALE", 0)), ("1:50", 1));
    assert!((longest_dash(&d) - 25.0).abs() < 1e-6, "dash {}", longest_dash(&d));
}

/// `d` saved as a DWG and opened again.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn through_dwg(d: &Drawing) -> Drawing {
    cadcraft_io::dwg_worker::allow_in_process();
    cadcraft_io::read(&cadcraft_io::write(d, "x.dwg").unwrap(), "x.dwg").unwrap()
}

/// The DWG writer gives a drawing that has no variable dictionary one with CANNOSCALE in it and no
/// MSLTSCALE. That is no switch: the drawing is off after the save, and after the next one, if
/// nobody touched MSLTSCALE and if it was switched off.
#[test]
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
fn a_dwg_save_does_not_switch_msltscale_on() {
    for (what, mut d) in [("read", drawing(None)), ("made here", Drawing::new_metric())] {
        for off in [false, true] {
            if off {
                d.header.set_i64("MSLTSCALE", 0);
            }
            let once = through_dwg(&d);
            for (saves, back) in [(1, &once), (2, &through_dwg(&once))] {
                assert_eq!(back.header.i64("MSLTSCALE", 0), 0, "{what}, switched off: {off}, saves: {saves}");
            }
        }
    }
    // A file that means 1 goes on doing so.
    assert_eq!(through_dwg(&with_scale_only()).header.i64("MSLTSCALE", 0), 1);
}

/// The writer and the reader agree on when a file has a current annotation scale: an entry whose
/// object has no value is none, so switching MSLTSCALE on beside it is saved.
#[test]
fn a_scale_entry_without_a_value_switches_nothing_on() {
    let mut d = read(&FIXTURE.replace("3 MSLTSCALE\n", "3 CANNOSCALE\n").replace("1 MSLTSCALE_VALUE\n", ""));
    assert_eq!(d.header.i64("MSLTSCALE", 0), 0);
    d.header.set_i64("MSLTSCALE", 1);
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(back.header.i64("MSLTSCALE", 0), 1);
}

/// A dictionary that names one object for both variables: the value goes into an object of its own,
/// not over the name of the scale.
#[test]
fn msltscale_is_not_written_over_the_scale() {
    let mut d = with_scale_only();
    for o in &mut std::sync::Arc::make_mut(&mut d.foreign).objects {
        let Some(at) = o.tags.iter().position(|t| t.code == 3 && t.value == "CANNOSCALE") else { continue };
        let mut both = o.tags[at..at + 2].to_vec();
        both[0].value = "MSLTSCALE".into();
        o.tags.splice(at..at, both);
    }
    let mut d = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    for value in [0, 1] {
        d.header.set_i64("MSLTSCALE", value);
        d = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
        assert_eq!((d.header.str("CANNOSCALE", "").as_str(), d.header.i64("MSLTSCALE", 0)), ("1:50", value));
    }
}

/// A value set in the drawing (SETVAR puts it in the header) is the one the saved file has,
/// whatever the file had: the entry, the dictionary without it, or neither.
#[test]
fn a_changed_msltscale_is_saved() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut names = vec!["x.dxf"];
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        names.push("x.dwg");
    }
    let sources = [
        ("switched off in the file", drawing(Some("0"))),
        ("switched on in the file", drawing(Some("1"))),
        ("with a scale only", with_scale_only()),
        ("without the entry", drawing(None)),
        ("made here", Drawing::new_metric()),
    ];
    for name in names {
        for (what, d) in &sources {
            let read = d.header.i64("MSLTSCALE", 0);
            let mut d = d.clone();
            for value in [1 - read, read] {
                d.header.set_i64("MSLTSCALE", value);
                d = cadcraft_io::read(&cadcraft_io::write(&d, name).unwrap(), name).unwrap();
                assert_eq!(d.header.i64("MSLTSCALE", 0), value, "{what}, saved as {name}");
            }
        }
    }
}
