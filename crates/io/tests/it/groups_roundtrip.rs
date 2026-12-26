//! Groups (#417) survive a DWG round trip through the DXF bridge (the DXF round trip is in
//! `tables_objects_roundtrip`).

use cadcraft_doc::{Common, Drawing, EntityKind, Group, Line, Space};
use cadcraft_geom::Vec3;
#[cfg(not(target_arch = "wasm32"))]
use cadcraft_io::{SaveOptions, Version};

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn groups_survive_dwg_round_trip() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_imperial();
    let mut line = |x: f64| {
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 10.0, 0.0) })).expect("line")
    };
    let (a, b) = (line(0.0), line(5.0));
    d.groups.push(Group { name: "Doors".into(), description: "front".into(), selectable: false, members: vec![b, a] });
    d.groups.push(Group { name: "*A1".into(), description: String::new(), selectable: true, members: vec![a] });
    let bytes = cadcraft_io::write(&d, "groups.dwg").expect("write dwg");
    let r = cadcraft_io::read(&bytes, "groups.dwg").expect("read dwg");
    let got: Vec<(&str, &str, bool, Vec<f64>)> = r
        .groups
        .iter()
        .map(|g| {
            let xs = g.members.iter().filter_map(|h| match &r.entity(*h)?.kind {
                EntityKind::Line(l) => Some(l.a.x),
                _ => None,
            });
            (g.name.as_str(), g.description.as_str(), g.selectable, xs.collect())
        })
        .collect();
    assert_eq!(got, vec![("Doors", "front", false, vec![5.0, 0.0]), ("*A1", "", true, vec![0.0])]);
}

/// A DXF with one LINE (handle 2A) and the given groups in ACAD_GROUP: `n` empty anonymous
/// groups `*A1`..`*An`, then the `named` ones `(name, handle, description)`, each holding the line.
fn groups_dxf(n: usize, named: &[(&str, &str, &str)]) -> String {
    let mut dict = String::from("0\nDICTIONARY\n5\nC\n3\nACAD_GROUP\n350\nD\n0\nDICTIONARY\n5\nD\n330\nC\n");
    let mut groups = String::new();
    for i in 1..=n {
        let h = format!("{:X}", 0x1000 + i);
        dict.push_str(&format!("3\n*A{i}\n350\n{h}\n"));
        groups.push_str(&format!("0\nGROUP\n5\n{h}\n330\nD\n300\n\n70\n1\n71\n1\n"));
    }
    for (name, h, text) in named {
        dict.push_str(&format!("3\n{name}\n350\n{h}\n"));
        groups.push_str(&format!("0\nGROUP\n5\n{h}\n330\nD\n300\n{text}\n70\n0\n71\n1\n340\n2A\n"));
    }
    format!(
        "0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n2A\n8\n0\n10\n0\n20\n0\n11\n1\n21\n1\n0\nENDSEC\n\
         0\nSECTION\n2\nOBJECTS\n{dict}{groups}0\nENDSEC\n0\nEOF\n"
    )
}

/// Drawings can carry hundreds of thousands of empty anonymous groups (#862). Every group
/// arrives, and a name repeated in another case still keeps one group, the later definition.
#[test]
fn many_anonymous_groups_read_and_names_merge_case_insensitively() {
    const N: usize = 20_000;
    let dxf = groups_dxf(N, &[("Doors", "100", "first"), ("DOORS", "101", "second")]);
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).expect("read");
    assert_eq!(d.groups.len(), N + 1);
    assert!(d.groups.iter().take(N).enumerate().all(|(i, g)| g.name == format!("*A{}", i + 1) && g.members.is_empty()));
    let doors: Vec<(&str, &str, usize)> = d
        .groups
        .iter()
        .filter(|g| g.name.eq_ignore_ascii_case("doors"))
        .map(|g| (g.name.as_str(), g.description.as_str(), g.members.len()))
        .collect();
    assert_eq!(doors, [("DOORS", "second", 1)]);
}

/// Reading groups scales linearly (#862): 16 times the groups take about 16 to 20 times as long,
/// where the former quadratic lookups took about 256 times as long. The bound compares the two
/// sizes with each other, not with a wall-clock limit, and leaves room for timing noise; each
/// size is timed as the best of three reads.
#[test]
fn reading_groups_scales_linearly() {
    let best_of_three = |n: usize| {
        let dxf = groups_dxf(n, &[]);
        (0..3)
            .map(|_| {
                let t = std::time::Instant::now();
                let d = cadcraft_io::read_dxf(dxf.as_bytes()).expect("read");
                assert_eq!(d.groups.len(), n);
                t.elapsed()
            })
            .min()
            .unwrap_or_default()
    };
    let small = best_of_three(2_500);
    let large = best_of_three(40_000);
    let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-6);
    assert!(ratio < 64.0, "16x the groups took {ratio:.1}x as long ({small:?} -> {large:?})");
}

#[cfg(not(target_arch = "wasm32"))]
type Links = std::collections::BTreeMap<String, Vec<String>>;

/// The GROUP objects of a DXF, by handle, with their members (340), the reactors (330 in
/// `{ACAD_REACTORS`) of every record, and the entities' handles.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn groups_and_reactors(dxf: &[u8]) -> (Links, Links, Vec<String>) {
    let tags = craft_dxf::parse(dxf).expect("parse");
    let (mut groups, mut reactors, mut entities) = (Links::new(), Links::new(), Vec::new());
    for s in craft_dxf::sections(&tags).iter().filter(|s| matches!(s.name.as_str(), "BLOCKS" | "ENTITIES" | "OBJECTS")) {
        for (kind, t) in craft_dxf::records(&s.tags) {
            let Some(h) = t.iter().find(|t| t.code == 5).map(craft_dxf::Tag::str) else { continue };
            let named: Vec<String> = t
                .iter()
                .skip_while(|t| t.code != 102 || t.str() != "{ACAD_REACTORS")
                .take_while(|t| t.str() != "}")
                .filter(|t| t.code == 330)
                .map(|t| t.str())
                .collect();
            reactors.insert(h.clone(), named);
            if kind == "GROUP" {
                groups.insert(h, t.iter().filter(|t| t.code == 340).map(|t| t.str()).collect());
            } else if s.name != "OBJECTS" {
                entities.push(h);
            }
        }
    }
    (groups, reactors, entities)
}

/// #4808: an entity CADCraft keeps as it was read (a type it doesn't model) stays in its group, and
/// names the group as a reactor like the other members do. One the file can't hold is in neither:
/// a proxy of a class the drawing doesn't list, or a region's SAT text in a DXF from 2013 on.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_group_keeps_the_members_kept_as_raw_records() {
    cadcraft_io::dwg_worker::allow_in_process();
    let dxf = "0\nSECTION\n2\nENTITIES\n\
         0\nLINE\n5\n2A\n8\n0\n10\n0\n20\n0\n11\n1\n21\n1\n\
         0\nACME_WALL\n5\n2B\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcmeWall\n40\n2.5\n\
         0\nACAD_PROXY_ENTITY\n5\n2C\n100\nAcDbEntity\n8\n0\n100\nAcDbProxyEntity\n90\n498\n91\n777\n\
         0\nREGION\n5\n2D\n100\nAcDbEntity\n8\n0\n100\nAcDbModelerGeometry\n70\n1\n1\n700 1 1 0\n3\nEnd-of-ACIS-data\n\
         0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n\
         0\nDICTIONARY\n5\nC\n3\nACAD_GROUP\n350\nD\n0\nDICTIONARY\n5\nD\n330\nC\n3\nWALLS\n350\n30\n\
         0\nGROUP\n5\n30\n330\nD\n300\nkept\n70\n0\n71\n1\n340\n2C\n340\n2B\n340\n2D\n340\n2A\n0\nENDSEC\n0\nEOF\n";
    let save = |d: &Drawing, name: &str, version| {
        cadcraft_io::write_with(d, name, &SaveOptions { version: Some(version), ..Default::default() }).expect("write")
    };
    let mut d = cadcraft_io::read_dxf(dxf.as_bytes()).expect("read");
    assert_eq!(d.groups[0].members.len(), 4, "the group as read");
    for round in 1..=2 {
        for (version, want) in [(Version::R2000, &["2B", "2D", "2A"][..]), (Version::R2007, &["2B", "2D", "2A"]), (Version::R2018, &["2B", "2A"])] {
            let (groups, reactors, entities) = groups_and_reactors(&save(&d, "walls.dxf", version));
            let (group, members) = groups.first_key_value().expect("the group");
            assert_eq!(members, want, "{version:?} round {round}");
            for m in members {
                assert!(entities.contains(m), "{version:?} round {round}: {m}");
                assert_eq!(&reactors[m], std::slice::from_ref(group), "{version:?} round {round}: {m}");
            }
        }
        // A DWG has no form for the wall: the group doesn't name it, and keeps the others.
        for version in [Version::R2004, Version::R2018] {
            let dwg = save(&d, "walls.dwg", version);
            let (groups, _, entities) = groups_and_reactors(&craft_dwg::dwg_to_dxf(&dwg).expect("a DXF of the DWG"));
            let members = groups.values().next().expect("the group");
            assert!(members.iter().all(|m| entities.contains(m)), "{version:?} round {round}: {members:?} of {entities:?}");
            assert_eq!(cadcraft_io::read(&dwg, "walls.dwg").expect("read dwg").groups[0].members.len(), 2, "{version:?} round {round}");
        }
        d = cadcraft_io::read_dxf(&save(&d, "walls.dxf", Version::R2007)).expect("read again");
    }
}

/// The entity types CADCraft doesn't model that the DWG library has a form for.
#[cfg(not(target_arch = "wasm32"))]
const DWG_FORMS: [&str; 36] = [
    "3DSOLID",
    "REGION",
    "BODY",
    "SURFACE",
    "PLANESURFACE",
    "EXTRUDEDSURFACE",
    "LOFTEDSURFACE",
    "REVOLVEDSURFACE",
    "SWEPTSURFACE",
    "NURBSURFACE",
    "MESH",
    "OLEFRAME",
    "OLE2FRAME",
    "ARCALIGNEDTEXT",
    "RTEXT",
    "SHAPE",
    "MPOLYGON",
    "ARC_DIMENSION",
    "LARGE_RADIAL_DIMENSION",
    "PDFUNDERLAY",
    "DWFUNDERLAY",
    "DGNUNDERLAY",
    "LIGHT",
    "CAMERA",
    "SECTIONOBJECT",
    "SECTIONLINE",
    "DRAWINGVIEW",
    "ACDBVIEWREPBLOCKREFERENCE",
    "POSITIONMARKER",
    "GEOPOSITIONMARKER",
    "COORDINATION_MODEL",
    "NAVISWORKSMODEL",
    "ACDBPOINTCLOUD",
    "POINTCLOUD",
    "ACDBPOINTCLOUDEX",
    "POINTCLOUDEX",
];

/// #4808: a group in a DWG names every member the DWG holds, also of the types CADCraft doesn't
/// model, and none that the DWG library left out: a type it doesn't know (here by its letter
/// case), or one it reads in no block, on a second layout. What the DWG holds outside the group (a
/// `3DLINE`, which becomes a line) doesn't name it either.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_group_in_a_dwg_names_the_raw_members_the_dwg_holds() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n2A\n8\n0\n10\n0\n20\n0\n11\n1\n21\n1\n");
    for (i, kind) in DWG_FORMS.iter().chain(&["mesh", "ole2frame", "3DLINE"]).enumerate() {
        dxf += &format!("0\n{kind}\n5\n{:X}\n100\nAcDbEntity\n8\n0\n", 0x100 + i);
    }
    dxf += "0\nENDSEC\n0\nEOF\n";
    let read = cadcraft_io::read_dxf(dxf.as_bytes()).expect("read");
    let mut d = Drawing::new_metric();
    let second = Space::Paper(d.layouts[1].name.clone());
    for e in read.model.iter() {
        for space in [&Space::Model, &second] {
            d.add(space, e.common.clone(), e.kind.clone()).expect("an entity");
        }
    }
    let members = d.model.iter().chain(d.layouts[1].entities.iter()).map(|e| e.handle).collect();
    d.groups.push(Group { name: "MIXED".into(), description: String::new(), selectable: true, members });
    for version in [Version::R2004, Version::R2010, Version::R2018] {
        let dwg = cadcraft_io::write_with(&d, "mixed.dwg", &SaveOptions { version: Some(version), ..Default::default() }).expect("write");
        let (groups, reactors, entities) = groups_and_reactors(&craft_dwg::dwg_to_dxf(&dwg).expect("a DXF of the DWG"));
        let (group, named) = groups.first_key_value().expect("the group");
        assert!(named.iter().all(|h| entities.contains(h)), "{version:?}: {named:?}");
        for h in &entities {
            assert_eq!(reactors[h].contains(group), named.contains(h), "{version:?}: {h}");
        }
        for e in d.model.iter().chain(d.layouts[1].entities.iter()) {
            let listed = match &e.kind {
                EntityKind::Unknown(u) => DWG_FORMS.contains(&u.dxf_type.as_str()),
                _ => true,
            };
            let h = e.handle.hex();
            assert_eq!(named.contains(&h), listed && entities.contains(&h), "{version:?}: {h} {:?}", e.kind);
        }
        // Nothing of a known type is missing from model space.
        let held = d.model.iter().filter(|e| named.contains(&e.handle.hex())).count();
        assert_eq!(held, DWG_FORMS.len() + 1, "{version:?}: {named:?}");
        // On the second layout the 8 types read in ENTITIES only are left out: the other 28 and
        // the line stay in the group.
        let held_paper = d.layouts[1].entities.iter().filter(|e| named.contains(&e.handle.hex())).count();
        assert_eq!(held_paper, 29, "{version:?}: {named:?}");
    }
}
