//! Layer colour, lineweight, linetype and transparency set for one viewport in AutoCAD's form
//! (XRECORDs in the layer's extension dictionary) are drawn in that viewport only (#4380).

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::{Common, Drawing, EntityKind, Handle, Layer, Line, Lineweight, Space, Viewport};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_io::{read, write_dxf};
use cadcraft_render::{Options, VIEWPORT_CONTENT, build_plot};

type Groups = Vec<(String, String)>;

fn g(c: i32, v: impl Into<String>) -> (String, String) {
    (c.to_string(), v.into())
}

/// Where the `kind` table record named `name` has its handle (group 5).
fn handle_at(p: &[(String, String)], kind: &str, name: &str) -> usize {
    let starts = p.iter().enumerate().filter(|(_, (c, v))| c == "0" && v == kind).map(|(i, _)| i);
    let mut found = starts.filter_map(|i| {
        let end = i + 1 + p[i + 1..].iter().position(|(c, _)| c == "0")?;
        p[i..end].iter().any(|(c, v)| c == "2" && v.eq_ignore_ascii_case(name)).then_some(())?;
        Some(i + p[i..end].iter().position(|(c, _)| c == "5")?)
    });
    found.next().unwrap()
}

/// One property's record: a `102` group per (viewport, value).
fn record(handle: &str, name: &str, code: i32, values: &[(Handle, String)]) -> Groups {
    let mut r = vec![g(0, "XRECORD"), g(5, handle), g(330, "F000"), g(100, "AcDbXrecord"), g(280, "1")];
    for (vp, value) in values {
        r.extend([g(102, format!("{{ADSK_LYR_{name}_OVERRIDE")), g(335, vp.hex()), g(code, value.clone()), g(102, "}")]);
    }
    r
}

/// A line on layer DEMO (green, 0.25 mm) seen through viewports at paper y 75, 165 and 255.
fn drawing() -> (Drawing, [Handle; 3]) {
    let mut d = Drawing::new_metric();
    d.layers.push(Layer { color: Color::Index(3), lineweight: Lineweight::Mm100(25), ..Layer::new("DEMO") });
    if d.linetype("DASHED").is_none() {
        d.linetypes.push(cadcraft_doc::library::standard_linetypes().into_iter().find(|l| l.name == "DASHED").unwrap());
    }
    let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(80.0, 0.0, 0.0) });
    d.add(&Space::Model, Common { layer: "DEMO".into(), ..Common::default() }, line).unwrap();
    let paper = Space::Paper(d.layouts[0].name.clone());
    let vps = [(2, 75.0), (3, 165.0), (4, 255.0)].map(|(id, y)| {
        let vp = Viewport {
            center: Vec3::new(100.0, y, 0.0),
            width: 120.0,
            height: 40.0,
            view_center: Vec2::new(40.0, 0.0),
            view_height: 40.0,
            id,
            ..Viewport::default()
        };
        d.add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap()
    });
    (d, vps)
}

/// What is plotted through the viewport at paper y `at`: colour, lineweight and transparency, and
/// whether it is dashed.
fn plotted(d: &Drawing, at: f64) -> ((Rgb, f32, u8), bool) {
    let opts = Options { lineweights: true, transparency: true, ..Options::default() };
    let l = build_plot(d, &Space::Paper(d.layouts[0].name.clone()), &opts);
    let seen: Vec<_> = l.prims.iter().filter(|p| p.handle == VIEWPORT_CONTENT && l.points(p).iter().all(|q| (q.y - at).abs() < 5.0)).collect();
    let points: usize = seen.iter().map(|p| l.points(p).len()).sum();
    ((seen[0].color, seen[0].lw, seen[0].transparency), points > 2)
}

#[test]
fn layer_properties_set_for_a_viewport_are_plotted_in_it() {
    let (d, [low, high, _]) = drawing();
    let lines: Vec<String> = write_dxf(&d).lines().map(|l| l.trim().to_string()).collect();
    let mut p: Groups = lines.chunks(2).map(|c| (c[0].clone(), c[1].clone())).collect();
    let dashed = p[handle_at(&p, "LTYPE", "DASHED")].1.clone();
    let at = handle_at(&p, "LAYER", "DEMO") + 1;
    let demo = p[at - 1].1.clone();
    p.splice(at..at, [g(102, "{ACAD_XDICTIONARY"), g(360, "F000"), g(102, "}")]);
    let mut objects = vec![g(0, "DICTIONARY"), g(5, "F000"), g(330, demo), g(100, "AcDbDictionary"), g(280, "1"), g(281, "1")];
    for (key, h) in [("COLOR", "F001"), ("LINEWT", "F002"), ("LINETYPE", "F003"), ("ALPHA", "F004")] {
        objects.extend([g(3, format!("ADSK_XREC_LAYER_{key}_OVR")), g(350, h)]);
    }
    // Colour 1 (0xC3000001) and the true colour 1,2,3 (0xC2010203), as signed 32-bit values.
    objects.extend(record("F001", "COLOR", 420, &[(low, "-1023410175".into()), (high, "-1040121341".into())]));
    objects.extend(record("F002", "LINEWT", 91, &[(low, "50".into()), (high, "100".into())]));
    objects.extend(record("F003", "LINETYPE", 343, &[(low, dashed)]));
    objects.extend(record("F004", "ALPHA", 440, &[(high, "33554559".into())]));
    let section = p.iter().position(|(c, v)| c == "2" && v == "OBJECTS").unwrap();
    let end = section + p[section..].iter().position(|(c, v)| c == "0" && v == "ENDSEC").unwrap();
    p.splice(end..end, objects);
    let text: String = p.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect();

    let opened = read(text.as_bytes(), "a.dxf").unwrap();
    let saved = read(write_dxf(&opened).as_bytes(), "b.dxf").unwrap();
    for d in [&opened, &saved] {
        assert_eq!(plotted(d, 75.0).0, (Rgb(255, 0, 0), 0.5, 0));
        assert_eq!(plotted(d, 165.0).0, (Rgb(1, 2, 3), 1.0, 50));
        assert_eq!(plotted(d, 255.0).0, (Rgb(0, 255, 0), 0.25, 0), "a viewport that sets nothing");
        assert_eq!(d.layer("DEMO").unwrap().color, Color::Index(3), "the layer itself is unchanged");
    }
    // The linetype is checked as opened only.
    assert_eq!([75.0, 165.0, 255.0].map(|at| plotted(&opened, at).1), [true, false, false], "dashed");
}
