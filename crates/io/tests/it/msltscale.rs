//! MSLTSCALE: with it on, model space drawn on its own scales linetypes by the current annotation
//! scale. AutoCAD keeps it in the named object dictionary's `AcDbVariableDictionary` (a
//! DICTIONARYVAR, as for CANNOSCALE), not in the header, so the reader never saw it and every
//! dashed line in a drawing at 1:50 was drawn 50 times too dense.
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
