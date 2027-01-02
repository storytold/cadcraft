//! LandXML import: TIN surfaces become polyface meshes at their coordinates (points are written
//! northing, easting, elevation), and what isn't read is named in a read note.

use cadcraft_doc::{Drawing, EntityKind, PolyfaceMesh};

/// A small terrain at mine coordinates: a 2 × 2 grid of points, two triangles visible and a
/// third marked invisible (a hole), plus a grid surface and an alignment, which aren't read.
const SITE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- Made for this test. -->
<LandXML xmlns="http://www.landxml.org/schema/LandXML-1.2" version="1.2">
  <Units><Metric linearUnit="meter" areaUnit="squareMeter" volumeUnit="cubicMeter"/></Units>
  <Surfaces>
    <Surface name="Pit/Final">
      <Definition surfType="TIN">
        <Pnts>
          <P id="10">7450000.0 350000.0 3010.0</P>
          <P id="11">7450000.0 350100.0 3020.0</P>
          <P id="12">7450100.0 350000.0 3030.0</P>
          <P id="13">7450100.0 350100.0 3040.0</P>
        </Pnts>
        <Faces>
          <F>10 11 13</F>
          <F>10 13 12</F>
          <F i="1">11 13 12</F>
        </Faces>
      </Definition>
    </Surface>
    <Surface name="Grid">
      <Definition surfType="grid"><Pnts><P id="1">0 0 0</P></Pnts></Definition>
    </Surface>
  </Surfaces>
  <Alignments><Alignment name="Haul road"/></Alignments>
</LandXML>
"#;

fn meshes(d: &Drawing) -> Vec<(&str, &PolyfaceMesh)> {
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::PolyfaceMesh(m) => Some((e.common.layer.as_str(), m)),
            _ => None,
        })
        .collect()
}

#[test]
fn tin_surface_becomes_a_polyface_mesh_at_its_coordinates() {
    let d = cadcraft_io::read(SITE.as_bytes(), "site.xml").unwrap();
    let m = meshes(&d);
    assert_eq!(m.len(), 1, "the TIN is read, the grid surface is not");
    let (layer, mesh) = m[0];
    assert!(d.layers.by_name(layer).is_some(), "the surface's layer exists");
    assert!(layer.starts_with("Pit") && !layer.contains('/'), "named after the surface, without characters layer names can't hold: {layer}");

    // Northing, easting, elevation → X east, Y north, Z up.
    for v in &mesh.vertices {
        assert!(v.x < v.y, "X is the easting (350 000), Y the northing (7 450 000): {v:?}");
        assert!(v.z > 3000.0, "the elevation is kept: {v:?}");
    }
    let low = mesh.vertices.iter().map(|v| v.z).fold(f64::INFINITY, f64::min);
    let corner = mesh.vertices.iter().find(|v| v.z == low).unwrap();
    assert!(mesh.vertices.iter().all(|v| v.x >= corner.x && v.y >= corner.y), "the lowest point is the south-west corner, as written");

    let faces = mesh.faces3d();
    assert_eq!(faces.len(), 2, "both visible faces are drawn and the invisible one is left out");
    assert!(d.read_notes.iter().any(|n| n.contains("grid") && n.contains("Alignments")), "what isn't read is named: {:?}", d.read_notes);
}

#[test]
fn a_landxml_file_is_known_by_its_content_too() {
    let named = cadcraft_io::read(SITE.as_bytes(), "site.xml").unwrap();
    for name in ["surface.export", "surface"] {
        // A name without an extension means DXF, but the content says otherwise.
        let unnamed = cadcraft_io::read(SITE.as_bytes(), name).unwrap();
        assert_eq!(meshes(&named).len(), meshes(&unnamed).len(), "{name}");
    }
}

/// What may come before the root element doesn't hide it: a document type declaration, a comment
/// of any length, UTF-16.
#[test]
fn a_landxml_file_is_known_by_its_content_whatever_comes_first() {
    let long = SITE.replace("Made for this test.", &"Made for this test. ".repeat(1000));
    let doctype = SITE.replace("<!-- Made for this test. -->", "<!DOCTYPE LandXML [<!ELEMENT LandXML ANY>]>");
    let utf16: Vec<u8> = "\u{feff}".chars().chain(SITE.chars()).flat_map(|c| (c as u16).to_le_bytes()).collect();
    for (what, bytes) in [("a long comment", long.as_bytes()), ("a document type", doctype.as_bytes()), ("UTF-16", &utf16)] {
        let d = cadcraft_io::read(bytes, "surface.export").unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(meshes(&d).len(), 1, "{what}");
    }
}

#[test]
fn a_dxf_named_xml_is_still_read_as_dxf() {
    let dxf = cadcraft_io::write(&Drawing::new_metric(), "a.dxf").unwrap();
    assert!(cadcraft_io::read(&dxf, "a.xml").is_ok());
    let e = cadcraft_io::read(b"neither of them", "a.xml").unwrap_err().to_string();
    assert!(e.contains("not LandXML"), "{e}");
}

#[test]
fn a_file_cut_short_is_an_error() {
    let after_surface = SITE.find("</Surface>").unwrap() + "</Surface>".len();
    let inside_surface = SITE.find("<F>10 13 12").unwrap();
    for end in [after_surface, inside_surface] {
        assert!(cadcraft_io::read(&SITE.as_bytes()[..end], "x.xml").is_err(), "cut at {end}");
    }
}

#[test]
fn the_data_a_surface_was_made_from_is_named_when_left_out() {
    let source = "<SourceData><Breaklines><Breakline><PntList3D>0 0 0 1 1 1</PntList3D></Breakline></Breaklines><Boundaries/></SourceData>";
    let t = SITE.replacen("<Definition surfType=\"TIN\">", &format!("{source}<Definition surfType=\"TIN\">"), 1);
    let d = cadcraft_io::read(t.as_bytes(), "x.xml").unwrap();
    assert_eq!(meshes(&d)[0].1.faces3d().len(), 2, "the faces are still read");
    assert!(d.read_notes.iter().any(|n| n.contains("Breaklines") && n.contains("Boundaries")), "{:?}", d.read_notes);
}

/// Faces find their points whichever comes first, and ids are compared as text: `010` is not `10`.
#[test]
fn faces_name_points_by_id_in_any_order() {
    let (points, faces) = (SITE.find("<Pnts>").unwrap(), SITE.find("<Faces>").unwrap());
    let end = SITE.find("</Definition>").unwrap();
    let swapped = [&SITE[..points], &SITE[faces..end], &SITE[points..faces], &SITE[end..]].concat();
    let corners = |t: &str| {
        let d = cadcraft_io::read(t.as_bytes(), "x.xml").unwrap();
        meshes(&d)[0].1.faces3d().iter().map(|f| f.corners.map(|c| (c.x, c.y, c.z))).collect::<Vec<_>>()
    };
    assert_eq!(corners(SITE), corners(&swapped));

    let padded = SITE.replace("<F>10 11 13</F>", "<F>010 11 13</F>");
    assert_eq!(corners(&padded).len(), 1, "no point is called `010`");
    let words = SITE.replace("\"10\"", "\"010\"").replace("<F>10 11 13</F>", "<F>010 11 13</F>");
    assert_eq!(corners(&words).len(), 1, "`010` is a point and `10` no longer is");
}

#[test]
fn hostile_or_empty_landxml_is_an_error_not_a_panic() {
    let bad = [
        "",
        "<html><body/></html>",
        "<LandXML>",
        "<LandXML><Surfaces><Surface><Definition surfType=\"TIN\"><Pnts><P id=\"1\">1e999 0 0</P></Pnts><Faces><F>1 1 1</F></Faces></Definition></Surface></Surfaces></LandXML>",
        "<LandXML><Surfaces><Surface><Definition><Faces><F>1 2 3</F></Faces></Definition></Surface></Surfaces></LandXML>",
        "<LandXML><Surfaces><Surface><Definition><Pnts><P id=\"1\">0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0</P></Pnts><Faces><F>1 1</F><F>1 2 3 4 5</F></Faces></Definition></Surface></Surfaces></LandXML>",
        "<LandXML><Alignments/></LandXML>",
    ];
    for t in bad {
        assert!(cadcraft_io::read(t.as_bytes(), "x.xml").is_err(), "{t}");
    }
    // A face naming a point that isn't there is left out and counted; the rest is read.
    let partial = SITE.replace("<F>10 13 12</F>", "<F>10 13 99</F>");
    let d = cadcraft_io::read(partial.as_bytes(), "x.xml").unwrap();
    assert_eq!(meshes(&d)[0].1.faces3d().len(), 1);
    assert!(d.read_notes.iter().any(|n| n.contains("invalid")), "{:?}", d.read_notes);

    // So is a face that repeats a point: it has no area.
    let repeated = SITE.replace("<F>10 13 12</F>", "<F>10 13 13</F><F>10 11 13 10</F>");
    let d = cadcraft_io::read(repeated.as_bytes(), "x.xml").unwrap();
    assert_eq!(meshes(&d)[0].1.faces3d().len(), 1);
    assert!(d.read_notes.iter().any(|n| n.contains("2 faces") && n.contains("repeating a point")), "{:?}", d.read_notes);

    // A point whose elevation can't be read is invalid, not a point at elevation 0.
    let unreadable = SITE.replace("3020.0</P>", "3020m</P>");
    let d = cadcraft_io::read(unreadable.as_bytes(), "x.xml").unwrap();
    let mesh = meshes(&d)[0].1;
    assert!(mesh.vertices.iter().all(|v| v.z > 3000.0), "no point lands at elevation 0");
    assert_eq!(mesh.faces3d().len(), 1, "the face using that point is left out");
    assert!(d.read_notes.iter().any(|n| n.contains("invalid")), "{:?}", d.read_notes);

    // A point without an id can't be named by a face, and doesn't take the id of a later one.
    let unnamed = SITE.replace(r#"<P id="10">"#, "<P>").replace(r#"<P id="11">"#, r#"<P id="1">"#).replace("<F>10 11 13</F>", "<F>1 13 12</F>");
    let d = cadcraft_io::read(unnamed.as_bytes(), "x.xml").unwrap();
    let mesh = meshes(&d)[0].1;
    assert_eq!(mesh.faces3d().len(), 1, "the face naming the unnamed point is left out, the one naming `1` is read");
    assert!(mesh.faces3d()[0].corners.iter().any(|c| c.z == 3020.0), "`1` is the point that says so: {:?}", mesh.faces3d()[0]);
    assert!(d.read_notes.iter().any(|n| n.contains("invalid")), "{:?}", d.read_notes);

    // A value split across pieces of text (here CDATA, then text) that outgrows the limit is
    // invalid, not the pieces that fit.
    let pad = " ".repeat(200);
    let split =
        SITE.replace("<P id=\"11\">7450000.0 350100.0 3020.0</P>", &format!("<P id=\"11\"><![CDATA[7450000.0 350100.0 3020{pad}]]>.5{pad}</P>"));
    let d = cadcraft_io::read(split.as_bytes(), "x.xml").unwrap();
    assert!(meshes(&d)[0].1.vertices.iter().all(|v| v.z != 3020.0), "the elevation isn't cut to 3020");
    assert!(d.read_notes.iter().any(|n| n.contains("invalid")), "{:?}", d.read_notes);
}

#[test]
fn a_namespace_prefix_on_the_elements_is_read_the_same() {
    let prefixed = r#"<?xml version="1.0"?>
<lx:LandXML xmlns:lx="http://www.landxml.org/schema/LandXML-1.2" version="1.2">
  <lx:Units><lx:Metric linearUnit="meter"/></lx:Units>
  <lx:Surfaces><lx:Surface name="Pit"><lx:Definition surfType="TIN">
    <lx:Pnts><lx:P id="1">0 0 10</lx:P><lx:P id="2">0 10 20</lx:P><lx:P id="3">10 0 30</lx:P></lx:Pnts>
    <lx:Faces><lx:F>1 2 3</lx:F></lx:Faces>
  </lx:Definition></lx:Surface></lx:Surfaces>
</lx:LandXML>"#;
    let d = cadcraft_io::read(prefixed.as_bytes(), "surface").unwrap();
    assert_eq!(meshes(&d)[0].1.faces3d().len(), 1);
    assert!(!d.read_notes.iter().any(|n| n.contains("units")), "{:?}", d.read_notes);
}

#[test]
fn units_that_are_not_read_are_named() {
    let known = cadcraft_io::read(SITE.as_bytes(), "x.xml").unwrap();
    assert!(!known.read_notes.iter().any(|n| n.contains("units")), "{:?}", known.read_notes);
    let element = r#"<Units><Metric linearUnit="meter" areaUnit="squareMeter" volumeUnit="cubicMeter"/></Units>"#;
    for (units, says) in [
        (r#"<Units><Metric linearUnit="furlong"/></Units>"#, "`furlong` isn't known"),
        ("<Units><Metric/></Units>", "gives no linear unit"),
        ("<Units/>", "gives no linear unit"),
        ("", "has no `<Units>`"),
    ] {
        let t = SITE.replace(element, units);
        let d = cadcraft_io::read(t.as_bytes(), "x.xml").unwrap();
        assert!(d.read_notes.iter().any(|n| n.contains(says) && n.contains("default units")), "{units}: {:?}", d.read_notes);
        assert_eq!(meshes(&d).len(), 1, "the surface is still read");
    }
}

#[test]
fn a_truncated_or_damaged_landxml_file_is_never_a_panic() {
    let whole = SITE.as_bytes();
    for len in 0..whole.len() {
        let _ = cadcraft_io::read(&whole[..len], "x.xml");
    }
    for at in 0..whole.len() {
        for byte in [0x00, 0xFF, b'<', b'>', b'"', b'0', b' '] {
            let mut damaged = whole.to_vec();
            damaged[at] = byte;
            let _ = cadcraft_io::read(&damaged, "x.xml");
        }
    }
}
