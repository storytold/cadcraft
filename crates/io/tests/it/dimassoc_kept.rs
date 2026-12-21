//! Synthetic round trips based on adirbiton's CADCraft #2096 (c30a7d7d),
//! extended for mixed, dependent and nested picks. DWG shares the pinned reader.

#[path = "support/dimassoc.rs"]
mod fixture;

use cadcraft_doc::{EntityKind, Handle};
use craft_dxf::Tag;
use fixture::{source, written};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Both fixture associations: (dimension, linked line).
fn both() -> Vec<(String, String)> {
    vec![("31".into(), "30".into()), ("51".into(), "50".into())]
}

#[test]
fn mixed_owner_and_sources_have_one_consistent_link_each() -> TestResult {
    let drawing = cadcraft_io::read_dxf(fixture::mixed().as_bytes())?;
    let text = cadcraft_io::write_dxf(&drawing);
    assert_eq!(written(&text)?, both());
    let tags = craft_dxf::parse(text.as_bytes())?;
    let records = craft_dxf::records(&tags);
    let id = |r: &[Tag]| r.iter().find(|t| t.code == 5).map(Tag::str);
    let (_, assoc) =
        records.iter().find(|(k, r)| k == "DIMASSOC" && r.iter().any(|t| t.code == 331 && t.str() == "52")).ok_or("missing association")?;
    let reactor = id(assoc).ok_or("missing handle")?;
    assert_ne!(reactor, "61", "exercise the new object handle, not just an unchanged one");
    for h in ["50", "51", "52"] {
        let (_, r) = records.iter().find(|(_, r)| id(r).as_deref() == Some(h)).ok_or("missing entity")?;
        assert_eq!(r.iter().filter(|t| t.code == 330 && t.str() == reactor).count(), 1);
        assert_eq!(r.iter().filter(|t| t.code == 1000 && t.str() == "ASSOC").count(), usize::from(h == "51"));
    }
    Ok(())
}

#[test]
fn continuation_does_not_replace_the_exact_second_link() -> TestResult {
    // Older readers take the continuation on 50 as the second pick unless xdata supplies it.
    let end = "1001\nCADCRAFT\n1000\nASSOC\n1002\n{\n1002\n{\n1000\np14\n1005\n52\n1070\n1\n1002\n}\n1002\n}\n";
    let input = fixture::mixed().replacen("72\n1\n331\n52", "72\n13\n331\n50", 1).replace("34\n0\n0\nENDSEC", &format!("34\n0\n{end}0\nENDSEC"));
    let mut d = cadcraft_io::read_dxf(input.as_bytes())?;
    let h = Handle(0x51);
    for _ in 0..2 {
        let a = d.foreign.dimassocs.get(&h).and_then(Option::as_ref).ok_or("missing retained body")?;
        assert_eq!(a.body.iter().filter(|t| t.code == 331).map(|t| t.value.as_str()).collect::<Vec<_>>(), ["50", "50", "52"]);
        assert_eq!(a.links, [cadcraft_doc::DimAssoc { point: "p14".into(), handle: Handle(0x52), snap: cadcraft_doc::AssocSnap::End }]);
        let text = cadcraft_io::write_dxf(&d);
        let tags = craft_dxf::parse(text.as_bytes())?;
        let records = craft_dxf::records(&tags);
        let (_, dim) =
            records.iter().find(|(k, r)| k == "DIMENSION" && r.iter().any(|t| t.code == 5 && t.str() == "51")).ok_or("missing dimension")?;
        let links: Vec<_> = dim.iter().filter(|t| matches!(t.code, 1000 | 1005 | 1070)).map(Tag::str).collect();
        assert_eq!(links, ["ASSOC", "p14", "52", "1"]);
        let back = cadcraft_io::read_dxf(text.as_bytes())?;
        assert_eq!(back.foreign.dimassocs.get(&h), Some(&Some(a.clone())));
        d = back;
    }
    Ok(())
}

#[test]
fn missing_standard_end_gets_a_reference_and_reactor_in_either_order() -> TestResult {
    for (flags, point, snap, expected) in [(1, "p14", 1, ["50", "52"]), (2, "p13", 0, ["52", "50"])] {
        let end = format!("1001\nCADCRAFT\n1000\nASSOC\n1002\n{{\n1002\n{{\n1000\n{point}\n1005\n52\n1070\n{snap}\n1002\n}}\n1002\n}}\n");
        let input = source()
            .replace("0\nDIMENSION\n5\n51", &format!("{}0\nDIMENSION\n5\n51", fixture::line("52", "1F", 20.)))
            .replace("330\n51\n90\n1", &format!("330\n51\n90\n{flags}"))
            .replace("34\n0\n0\nENDSEC", &format!("34\n0\n{end}0\nENDSEC"));
        let mut d = cadcraft_io::read_dxf(input.as_bytes())?;
        for _ in 0..2 {
            let text = cadcraft_io::write_dxf(&d);
            let tags = craft_dxf::parse(text.as_bytes())?;
            let records = craft_dxf::records(&tags);
            let (_, body) =
                records.iter().find(|(k, r)| k == "DIMASSOC" && r.iter().any(|t| t.code == 331 && t.str() == "50")).ok_or("missing pick")?;
            assert_eq!(body.iter().filter(|t| t.code == 331).map(Tag::str).collect::<Vec<_>>(), expected);
            let id = body.iter().find(|t| t.code == 5).ok_or("missing handle")?.str();
            let (_, line) = records.iter().find(|(k, r)| k == "LINE" && r.iter().any(|t| t.code == 5 && t.str() == "52")).ok_or("missing line")?;
            assert_eq!(line.iter().filter(|t| t.code == 330 && t.str() == id).count(), 1);
            d = cadcraft_io::read_dxf(text.as_bytes())?;
        }
    }
    Ok(())
}

/// Two independent instances share the same line. Only INSERT 53 was picked.
/// The published DXF table does not specify the order of nested 331s.
/// Our synthetic convention is outermost insert first. Preserve the input order.
fn shared_block(members: &[&str]) -> String {
    let insert =
        |id: &str, x: i32| format!("0\nINSERT\n5\n{id}\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n2\nWALL\n10\n{x}\n20\n20\n30\n0\n");
    let mut input = source()
        .replace("0\nDIMENSION\n5\n51", &format!("{}{}0\nDIMENSION\n5\n51", insert("53", 0), insert("54", 80)))
        .replace("72\n8\n331\n50\n", "72\n13\n331\n53\n331\n30\n");
    for h in members {
        input = input.replace(&format!("5\n{h}\n330\n"), &format!("5\n{h}\n102\n{{ACAD_REACTORS\n330\n61\n102\n}}\n330\n"));
    }
    input
}

#[test]
fn nested_pick_preserves_reverse_membership_across_saves() -> TestResult {
    for members in [vec![], vec!["53"], vec!["30"], vec!["30", "53"]] {
        let mut d = cadcraft_io::read_dxf(shared_block(&members).as_bytes())?;
        for _ in 0..2 {
            let text = cadcraft_io::write_dxf(&d);
            let tags = craft_dxf::parse(text.as_bytes())?;
            let records = craft_dxf::records(&tags);
            let id = |r: &[Tag]| r.iter().find(|t| t.code == 5).map(Tag::str);
            let (_, assoc) =
                records.iter().find(|(k, r)| k == "DIMASSOC" && r.iter().any(|t| t.code == 331 && t.str() == "53")).ok_or("missing block pick")?;
            let reactor = id(assoc).ok_or("missing handle")?;
            assert_eq!(assoc.iter().filter(|t| t.code == 331).map(Tag::str).collect::<Vec<_>>(), ["53", "30"]);
            for h in ["30", "53", "54"] {
                let (_, entity) = records.iter().find(|(_, r)| id(r).as_deref() == Some(h)).ok_or("missing source")?;
                let expected = members.contains(&h) || (members.is_empty() && h == "53");
                assert_eq!(
                    entity.iter().filter(|t| t.code == 330 && t.str() == reactor).count(),
                    usize::from(expected),
                    "source {h}, originally {members:?}"
                );
            }
            d = cadcraft_io::read_dxf(text.as_bytes())?;
        }
    }
    Ok(())
}

/// Original paper-space variation, with repeated 331s from the viewport to a model line.
#[test]
fn a_trans_space_pick_keeps_the_viewport_and_model_geometry() -> TestResult {
    let vp = "0\nVIEWPORT\n5\n53\n67\n1\n8\n0\n10\n20\n20\n20\n40\n50\n41\n50\n68\n2\n69\n2\n12\n20\n22\n20\n16\n0\n26\n0\n36\n1\n45\n50\n";
    let input = source()
        .replace("0\nDIMENSION\n5\n51", &format!("{vp}0\nDIMENSION\n5\n51"))
        .replace("330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbDimension", "100\nAcDbEntity\n67\n1\n8\n0\n100\nAcDbDimension")
        .replace("330\n51\n90\n1\n70\n0", "330\n51\n90\n1\n70\n1")
        .replace("331\n50\n", "331\n53\n331\n50\n");
    let mut d = cadcraft_io::read_dxf(input.as_bytes())?;
    for _ in 0..2 {
        let text = cadcraft_io::write_dxf(&d);
        d = cadcraft_io::read_dxf(text.as_bytes())?;
        let a = d.foreign.dimassocs.get(&Handle(0x51)).and_then(Option::as_ref).ok_or("missing paper pick")?;
        let path: Vec<_> = a.body.iter().filter(|t| matches!(t.code, 70 | 331)).map(|t| t.value.as_str()).collect();
        assert_eq!(path, ["1", "53", "50"]);
    }
    Ok(())
}

#[test]
fn whole_curve_edge_zero_uses_the_ordinary_single_link_writer() -> TestResult {
    let input = source().replace("72\n8\n331\n50\n73\n0", "72\n13\n331\n50\n73\n2");
    let drawing = cadcraft_io::read_dxf(input.as_bytes())?;
    assert!(!drawing.foreign.has_dimassoc(Handle(0x51)));
    let text = cadcraft_io::write_dxf(&drawing);
    assert_eq!(written(&text)?, both());
    let tags = craft_dxf::parse(text.as_bytes())?;
    assert!(tags.iter().any(|t| t.code == 1000 && t.str() == "ASSOC"));
    Ok(())
}

#[test]
fn a_broken_dependency_does_not_replace_the_valid_end() -> TestResult {
    for input in [
        fixture::mixed().replacen("331\n52\n", "331\nFFFF\n", 1),
        fixture::mixed().replacen("331\n52\n", "331\n51\n", 1),
        fixture::mixed().replacen("331\n52\n", "331\n50\n331\n52\n", 1),
    ] {
        let drawing = cadcraft_io::read_dxf(input.as_bytes())?;
        let text = cadcraft_io::write_dxf(&drawing);
        assert_eq!(written(&text)?, vec![("31".into(), "30".into()), ("51".into(), "52".into())]);
        assert!(!drawing.foreign.has_dimassoc(Handle(0x51)));
    }
    Ok(())
}

/// A secondary reference can be the only use of an object. Losing it
/// invalidates the retained body but leaves the direct end usable.
#[test]
fn losing_the_intersection_operand_keeps_the_direct_end() -> TestResult {
    let input = fixture::mixed()
        .replace("72\n8\n331\n50\n", "72\n11\n331\n50\n332\n55\n")
        .replace("0\nDIMENSION\n5\n51", "0\nLINE\n5\n55\n8\n0\n10\n-5\n20\n20\n11\n5\n21\n20\n0\nDIMENSION\n5\n51");
    let mut d = cadcraft_io::read_dxf(input.as_bytes())?;
    let text = cadcraft_io::write_dxf(&d);
    assert!(craft_dxf::parse(text.as_bytes())?.iter().any(|t| t.code == 332 && t.str() == "55"));
    assert!(d.model.remove(Handle(0x55)).is_some());
    let back = cadcraft_io::write_dxf(&d);
    assert_eq!(written(&back)?, [("31".into(), "30".into()), ("51".into(), "52".into())]);
    assert!(!craft_dxf::parse(back.as_bytes())?.iter().any(|t| t.code == 332 && t.str() == "55"));
    Ok(())
}

/// No straight segment can represent this vertex in the fallback DIMASSOC.
#[test]
fn rejected_body_keeps_curved_vertex_xdata() -> TestResult {
    let arc = "0\nLWPOLYLINE\n5\n52\n330\n1F\n100\nAcDbEntity\n8\n0\n100\nAcDbPolyline\n90\n2\n70\n0\n10\n0\n20\n20\n42\n1\n10\n10\n20\n20\n";
    let input = fixture::mixed().replace(&fixture::line("52", "1F", 20.), arc);
    let mut d = cadcraft_io::read_dxf(input.as_bytes())?;
    let dim = Handle(0x51);
    let check = |d: &cadcraft_doc::Drawing| -> TestResult {
        let Some(EntityKind::Dimension(dm)) = d.entity(dim).map(|e| &e.kind) else { return Err("missing dimension".into()) };
        assert_eq!(
            dm.assoc,
            [cadcraft_doc::DimAssoc { point: "p14".into(), handle: Handle(0x52), snap: cadcraft_doc::AssocSnap::Vertex { index: 1 } }]
        );
        Ok(())
    };
    check(&d)?;
    assert!(d.model.remove(Handle(0x50)).is_some());
    assert!(d.foreign.has_dimassoc(dim));
    assert_eq!(d.lost_dimassocs(), [dim]);
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes())?;
    assert!(!back.foreign.has_dimassoc(dim));
    check(&back)
}

/// Associations CADCraft does not model are written back, through two DXF saves.
#[test]
fn associations_cadcraft_doesnt_model_are_written_back_with_their_references() -> TestResult {
    let d = cadcraft_io::read_dxf(source().as_bytes())?;
    // Neither is in CADCraft's model: one is in a block, the other's snap isn't inferred.
    let dims = d.model.iter().chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    assert!(dims.filter_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm) } else { None }).all(|dm| dm.assoc.is_empty()));
    let text = cadcraft_io::write_dxf(&d);
    assert_eq!(written(&text)?, both());
    // Read back and saved again, they stay.
    let back = cadcraft_io::read_dxf(text.as_bytes())?;
    assert_eq!(written(&cadcraft_io::write_dxf(&back))?, both());
    Ok(())
}

/// Erasing the linked line drops its association and leaves no dangling reference.
#[test]
fn erasing_the_linked_geometry_drops_the_association() -> TestResult {
    let mut d = cadcraft_io::read_dxf(source().as_bytes())?;
    assert!(d.model.remove(Handle(0x50)).is_some());
    let text = cadcraft_io::write_dxf(&d);
    assert_eq!(written(&text)?, vec![("31".to_string(), "30".to_string())]);
    // No reference to the dropped object is left behind (the dimension's reactors among them).
    let tags = craft_dxf::parse(text.as_bytes())?;
    let handles: std::collections::HashSet<String> = tags.iter().filter(|t| t.code == 5).map(Tag::str).collect();
    for t in tags.iter().filter(|t| matches!(t.code, 330 | 331 | 350 | 360)) {
        assert!(t.str() == "0" || handles.contains(&t.str()), "dangling {} {}", t.code, t.str());
    }
    Ok(())
}

/// Both associations go into the DWG and survive a second DWG save.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn associations_go_into_the_dwg_and_back() -> TestResult {
    use acadrust::objects::ObjectType;
    cadcraft_io::dwg_worker::allow_in_process();
    let d = cadcraft_io::read_dxf(source().as_bytes())?;
    let mut bytes = cadcraft_io::write_with(&d, "out.dwg", &cadcraft_io::SaveOptions::default())?;
    for _ in 0..2 {
        let out = acadrust::DwgReader::from_stream(std::io::Cursor::new(&bytes)).read_with_stats()?;
        assert_eq!((out.stats.skipped_source_records, out.stats.recovered_errors), (0, 0));
        let mut found: Vec<(u64, bool)> = out
            .document
            .objects
            .values()
            .filter_map(|o| match o {
                ObjectType::Associative(a) if a.dxf_name.eq_ignore_ascii_case("DIMASSOC") => {
                    let dim = [0x31u64, 0x51].into_iter().find(|h| a.references_handle(acadrust::Handle::new(*h)))?;
                    let geometry = acadrust::Handle::new(if dim == 0x31 { 0x30 } else { 0x50 });
                    Some((dim, a.references_handle(geometry)))
                }
                _ => None,
            })
            .collect();
        found.sort_unstable();
        assert_eq!(found, [(0x31, true), (0x51, true)]);
        // The reopened DWG saves them again.
        let back = cadcraft_io::read(&bytes, "out.dwg")?;
        bytes = cadcraft_io::write_with(&back, "out.dwg", &cadcraft_io::SaveOptions::default())?;
    }
    Ok(())
}
