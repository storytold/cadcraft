//! Properties set on one attribute of a block reference (an ATTRIB's layer, colour, linetype,
//! lineweight and visibility) survive a DXF save and reopen; untouched attributes stay untouched.

use std::sync::Arc;

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::*;
use cadcraft_geom::Vec3;
use cadcraft_io::{read_dxf, write_dxf};

fn text(x: f64, value: &str) -> Text {
    Text {
        insert: Vec3::new(x, 0.0, 0.0),
        align_pt: None,
        height: 1.0,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    }
}

fn attrib(tag: &str, x: f64, props: AttribProps) -> Attrib {
    Attrib {
        tag: tag.into(),
        text: text(x, tag),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props,
        multiline: None,
        modes: Default::default(),
    }
}

/// Block TAGS with definitions OWN (layer 0), DEFLAYER (layer TXT) and RED (layer 0, red),
/// inserted on layer INS with the given attributes.
fn drawing(attribs: Vec<Attrib>) -> (Drawing, Handle) {
    let mut d = Drawing::new_metric();
    for l in ["TXT", "INS", "A"] {
        d.ensure_layer(l);
    }
    let mut blk = Block::new("TAGS");
    for (i, (tag, common)) in [
        ("OWN", Common::default()),
        ("DEFLAYER", Common { layer: "TXT".into(), ..Common::default() }),
        ("RED", Common { color: Color::Index(1), ..Common::default() }),
    ]
    .into_iter()
    .enumerate()
    {
        let e = Entity::new(Handle(0x100 + i as u64), EntityKind::AttDef(attrib(tag, 0.0, AttribProps::default())));
        blk.entities.push(Entity { common, ..e });
    }
    d.blocks.insert(blk.name.clone(), Arc::new(blk));
    let ins = Insert {
        block: "TAGS".into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs,
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    let h = d.add(&Space::Model, Common { layer: "INS".into(), ..Common::default() }, EntityKind::Insert(ins)).expect("add");
    (d, h)
}

fn reopened_attribs(d: &Drawing, h: Handle) -> Vec<Attrib> {
    let r = read_dxf(write_dxf(d).as_bytes()).expect("reopen");
    match &r.model.get(h).expect("insert kept").kind {
        EntityKind::Insert(i) => i.attribs.clone(),
        k => panic!("not an insert: {k:?}"),
    }
}

#[test]
fn attribute_properties_roundtrip() {
    let own = AttribProps {
        layer: Some("A".into()),
        color: Some(Color::True(Rgb(10, 20, 30))),
        linetype: Some("DASHED".into()),
        lineweight: Some(Lineweight::Mm100(50)),
        visible: None,
    };
    let red = AttribProps { color: Some(Color::ByLayer), ..AttribProps::default() };
    let (d, h) = drawing(vec![attrib("OWN", 0.0, own.clone()), attrib("DEFLAYER", 10.0, AttribProps::default()), attrib("RED", 20.0, red.clone())]);
    let a = reopened_attribs(&d, h);
    assert_eq!(a.len(), 3);
    assert_eq!(a[0].props, own);
    // Without properties of its own an ATTRIB is written with its definition's, so other readers
    // show it the same; reading those back gives the same drawing.
    assert_eq!(a[1].props.layer.as_deref(), Some("TXT"));
    assert_eq!((a[1].props.color, a[1].props.linetype.as_deref(), a[1].props.lineweight), (None, None, None));
    // ByLayer on an attribute whose definition is red stays ByLayer.
    assert_eq!(a[2].props.color, Some(Color::ByLayer));
}

#[test]
fn attributes_without_properties_stay_without() {
    let (d, h) = drawing(vec![attrib("OWN", 0.0, AttribProps::default()), attrib("NODEF", 10.0, AttribProps::default())]);
    let a = reopened_attribs(&d, h);
    assert_eq!(a.len(), 2);
    assert!(a.iter().all(|a| a.props.is_empty()), "{a:?}");
}

#[test]
fn many_attributes_are_written_without_comparing_every_pair_with_the_definitions() {
    // #1923: a reference with N attributes, and a multileader's block content with N, of a block
    // with N definitions, the tags N long ones alike up to their last characters, no attribute's
    // a definition's. Looking for each attribute's definition by comparing it with every one (for
    // the ATTRIB's properties, the multileader's attribute values) cost N x N comparisons of whole
    // tags (many seconds here); the definitions gathered by tag once cost milliseconds.
    const N: usize = 8000;
    let tag = |kind: char, i: usize| format!("{}{kind}{i:05}", "T".repeat(150));
    let mut d = Drawing::new_metric();
    let mut blk = Block::new("TAGS");
    for (h, i) in (0x100..).zip(0..N) {
        blk.entities.push(Entity::new(Handle(h), EntityKind::AttDef(attrib(&tag('D', i), 0.0, AttribProps::default()))));
    }
    d.blocks.insert(blk.name.clone(), Arc::new(blk));
    // The attributes carry a layer of their own, so the extents the writer takes need no lookup of
    // a definition's layer: each count below is the writer's own matching.
    let own_layer = AttribProps { layer: Some("0".into()), ..Default::default() };
    let ins = Insert {
        block: "TAGS".into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: (0..N).map(|i| attrib(&tag('A', i), 0.0, own_layer.clone())).collect(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    let m = MLeader {
        leaders: vec![vec![Vec3::ZERO]],
        landing: Vec3::new(10.0, 0.0, 0.0),
        dogleg: 1.0,
        text: None,
        style: "Standard".into(),
        arrow_size: 1.0,
        spline: false,
        block: Some(ins.clone()),
    };
    // A version with native multileaders: R2000 writes one as a leader and a block reference.
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2007), binary: false };
    // The reference and the multileader each look for the attributes' definitions in code of their
    // own, so each is written alone and counted alone: a scan in one would hide behind the other's
    // indexed lookups in a combined count.
    for (name, kind, written) in [("reference", EntityKind::Insert(ins), "ATTRIB"), ("multileader", EntityKind::MLeader(m), "MULTILEADER")] {
        let mut d = d.clone();
        d.add(&Space::Model, Common::default(), kind).expect("add");
        // Count the tag comparisons between the two sets rather than timing the write: a scan
        // compares every pair (N x N), the ordered lookup about log N per attribute, and none
        // means the matching was bypassed.
        let (dxf, cross_probes) = cadcraft_doc::TagKey::with_cross_probes(150, || cadcraft_io::write_with(&d, "x.dxf", &opts).expect("write"));
        let probes = cross_probes[0] + cross_probes[1];
        assert!((N..N * N / 8).contains(&probes), "{name}: expected indexed cross-set work, got {cross_probes:?}");
        // Building the index once costs about N log N comparisons within a set; rebuilding it for
        // each item costs N times that.
        assert!(cross_probes[2] < N * N / 8, "{name}: expected the index to be built once, got {cross_probes:?}");
        assert!(String::from_utf8(dxf).expect("text").contains(written), "{name}: {written} written");
    }
}

#[test]
fn hostile_attrib_groups_do_not_panic() {
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nINSERT\n5\n20\n8\n0\n66\n1\n2\nNOPE\n10\n0\n20\n0\n30\n0\n\
0\nATTRIB\n5\n21\n8\n\n6\n\n62\n99999\n420\n-5\n370\n-99999\n10\n0\n20\n0\n30\n0\n40\n1\n1\nv\n2\nT\n70\n0\n\
0\nSEQEND\n5\n22\n0\nENDSEC\n0\nEOF\n";
    let d = read_dxf(dxf.as_bytes()).expect("read");
    let EntityKind::Insert(i) = &d.model.iter().next().expect("insert").kind else { panic!("not an insert") };
    let p = &i.attribs.first().expect("attrib").props;
    assert_eq!((p.layer.as_deref(), p.linetype.as_deref()), (None, None), "empty names are not properties");
    let _ = write_dxf(&d);
}

/// The layer and colour of each attribute of each block reference in `d`, in file order.
fn layers_and_colors(d: &Drawing) -> Vec<(Option<String>, Option<Color>)> {
    let attribs = d.model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.attribs.clone()) } else { None });
    attribs.flatten().map(|a| (a.props.layer, a.props.color)).collect()
}

/// #3492: an ATTRIB on layer 0 of a reference on layer A stays on layer 0 when the drawing is read
/// and saved again, as DXF and as DWG; layer 0 means the reference's layer only for a definition.
#[test]
fn attribute_on_layer_zero_stays_on_layer_zero() {
    cadcraft_io::dwg_worker::allow_in_process();
    let attrib = |layer: &str, color: &str| format!("0\nATTRIB\n8\n{layer}\n{color}10\n0\n20\n1\n30\n0\n40\n1\n1\nv\n2\nT1\n70\n0\n");
    let insert = |x: u32, attrib: String| format!("0\nINSERT\n8\nA\n66\n1\n2\nBLK\n10\n{x}\n20\n0\n30\n0\n{attrib}0\nSEQEND\n8\nA\n");
    let dxf = format!(
        "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n70\n2\n0\nLAYER\n2\nA\n70\n0\n62\n3\n6\nCONTINUOUS\n\
0\nLAYER\n2\nB\n70\n0\n62\n5\n6\nCONTINUOUS\n0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nBLK\n70\n2\n10\n0\n20\n0\n30\n0\n3\nBLK\n\
0\nLINE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n5\n21\n0\n31\n0\n\
0\nATTDEF\n8\n0\n10\n0\n20\n1\n30\n0\n40\n1\n1\nx\n3\n\n2\nT1\n70\n0\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n{}{}{}0\nENDSEC\n0\nEOF\n",
        insert(0, attrib("0", "")),
        insert(10, attrib("B", "")),
        insert(20, attrib("0", "62\n1\n")),
    );
    let d = cadcraft_io::read(dxf.as_bytes(), "t.dxf").expect("read");
    let read = layers_and_colors(&d);
    assert_eq!(read.len(), 3);
    let layers: Vec<Option<&str>> = read.iter().map(|(l, _)| l.as_deref()).collect();
    assert_eq!(layers, [Some("0"), Some("B"), Some("0")], "as the file says");
    assert_eq!(read[2].1, Some(Color::Index(1)));
    for name in ["t.dxf", "t.dwg"] {
        let saved = cadcraft_io::write(&d, name).expect("write");
        let back = cadcraft_io::read(&saved, name).expect("reopen");
        assert_eq!(layers_and_colors(&back), read, "{name}: attribute layers or colours changed");
    }
}

/// #4181: an ATTRIB with no colour, linetype or lineweight groups is ByLayer, also where its
/// definition is red, dashed and 0.50 mm; it is drawn ByLayer and saved without those groups.
#[test]
fn attribute_without_properties_of_its_own_is_bylayer_not_its_definitions() {
    let dxf = "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLTYPE\n70\n1\n0\nLTYPE\n2\nDASHED\n70\n0\n3\n\n72\n65\n73\n2\n40\n0.75\n49\n0.5\n49\n-0.25\n0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nBLK\n70\n2\n10\n0\n20\n0\n30\n0\n3\nBLK\n\
0\nATTDEF\n8\n0\n6\nDASHED\n62\n1\n370\n50\n10\n0\n20\n1\n30\n0\n40\n1\n1\nx\n3\n\n2\nT1\n70\n0\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\n0\n66\n1\n2\nBLK\n10\n0\n20\n0\n30\n0\n\
0\nATTRIB\n8\n0\n10\n0\n20\n1\n30\n0\n40\n1\n1\nv\n2\nT1\n70\n0\n0\nSEQEND\n8\n0\n0\nENDSEC\n0\nEOF\n";
    let drawn = |d: &Drawing| {
        let def = d.blocks.get("BLK").expect("block").entities.iter().next().expect("attdef").common.clone();
        let EntityKind::Insert(i) = &d.model.iter().next().expect("insert").kind else { panic!("not an insert") };
        let c = i.attribs.first().expect("attrib").props.over(&def);
        (c.color, c.linetype.to_ascii_uppercase(), c.lineweight)
    };
    let bylayer = (Color::ByLayer, "BYLAYER".to_string(), Lineweight::ByLayer);
    let d = read_dxf(dxf.as_bytes()).expect("read");
    assert_eq!(drawn(&d), bylayer, "as read");
    let saved = write_dxf(&d);
    assert_eq!(drawn(&read_dxf(saved.as_bytes()).expect("reopen")), bylayer, "after a save");
}

/// A drawing with one INSERT on layer A in the model, whose block has an ATTDEF on layer C, and
/// an ATTRIB on `attrib_layer`; the layer table lists `table` only.
fn attrib_layer_dxf(attrib_layer: &str, table: &[&str]) -> String {
    let layers: String = table.iter().map(|n| format!("0\nLAYER\n2\n{n}\n70\n0\n62\n3\n6\nCONTINUOUS\n")).collect();
    format!(
        "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n70\n{}\n{layers}0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nBLK\n70\n2\n10\n0\n20\n0\n30\n0\n3\nBLK\n\
0\nATTDEF\n8\nC\n10\n0\n20\n1\n30\n0\n40\n1\n1\nx\n3\n\n2\nT1\n70\n0\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\nA\n66\n1\n2\nBLK\n10\n0\n20\n0\n30\n0\n\
0\nATTRIB\n8\n{attrib_layer}\n10\n0\n20\n1\n30\n0\n40\n1\n1\nv\n2\nT1\n70\n0\n0\nSEQEND\n8\nA\n0\nENDSEC\n0\nEOF\n",
        table.len()
    )
}

fn attrib_layer_names(d: &Drawing) -> Vec<Option<String>> {
    layers_and_colors(d).into_iter().map(|(l, _)| l).collect()
}

/// An ATTRIB on its reference's layer stays on it when its definition is on another layer.
#[test]
fn attribute_on_its_references_layer_does_not_follow_its_definition() {
    let d = cadcraft_io::read(attrib_layer_dxf("A", &["0", "A", "C"]).as_bytes(), "t.dxf").expect("read");
    let read = attrib_layer_names(&d);
    assert_eq!(read, [Some("A".to_string())], "its own layer, not the definition's C");
    let back = cadcraft_io::read(&cadcraft_io::write(&d, "t.dxf").expect("write"), "t.dxf").expect("reopen");
    assert_eq!(attrib_layer_names(&back), read, "changed by a save");
}

/// A layer only an ATTRIB names is added to the layer table, and the attribute stays on it.
#[test]
fn layer_only_an_attribute_names_is_added() {
    let d = cadcraft_io::read(attrib_layer_dxf("ONLYHERE", &["0", "A", "C"]).as_bytes(), "t.dxf").expect("read");
    assert!(d.layer("ONLYHERE").is_some(), "layer missing from the table");
    cadcraft_io::dwg_worker::allow_in_process();
    for name in ["t.dxf", "t.dwg"] {
        let back = cadcraft_io::read(&cadcraft_io::write(&d, name).expect("write"), name).expect("reopen");
        assert!(back.layer("ONLYHERE").is_some(), "{name}: layer lost");
        assert_eq!(attrib_layer_names(&back), [Some("ONLYHERE".to_string())], "{name}");
    }
}

/// Of two BLOCK records of one name the last is the block the drawing keeps, so its definition
/// is the one an attribute is compared with: the first defines the tag on C, the kept one on
/// layer 0, and an ATTRIB on its reference's layer then needs no layer of its own.
#[test]
fn attribute_is_compared_with_the_block_definition_that_is_kept() {
    let second = "0\nBLOCK\n8\n0\n2\nBLK\n70\n2\n10\n0\n20\n0\n30\n0\n3\nBLK\n\
0\nATTDEF\n8\n0\n10\n0\n20\n1\n30\n0\n40\n1\n1\nx\n3\n\n2\nT1\n70\n0\n0\nENDBLK\n8\n0\n";
    let dxf = attrib_layer_dxf("A", &["0", "A", "C"]).replacen("0\nENDBLK\n8\n0\n", &format!("0\nENDBLK\n8\n0\n{second}"), 1);
    let d = cadcraft_io::read(dxf.as_bytes(), "t.dxf").expect("read");
    let kept: Vec<&str> = d.blocks.get("BLK").expect("block").entities.iter().map(|e| e.common.layer.as_str()).collect();
    assert_eq!(kept, ["0"], "the last record is the block");
    assert_eq!(attrib_layer_names(&d), [None], "follows its reference, as its definition is on layer 0");
}

/// A drawing whose table lists layer 0 only, with `blocks` as the BLOCKS section's records.
fn blocks_dxf(blocks: &str) -> String {
    format!(
        "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n70\n1\n0\nLAYER\n2\n0\n70\n0\n62\n7\n6\nCONTINUOUS\n0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nBLOCKS\n{blocks}0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n"
    )
}

const LINE_ON_ONLYHERE: &str = "0\nLINE\n8\nONLYHERE\n10\n0\n20\n0\n30\n0\n11\n5\n21\n0\n31\n0\n";
const INSERT_WITH_ATTRIB_ON_ONLYHERE: &str = "0\nINSERT\n8\n0\n66\n1\n2\nBLK\n10\n0\n20\n0\n30\n0\n\
0\nATTRIB\n8\nONLYHERE\n10\n0\n20\n1\n30\n0\n40\n1\n1\nv\n2\nT1\n70\n0\n0\nSEQEND\n8\n0\n";

/// An ordinary block `name` holding `body`; its BLOCK and ENDBLK are on layer 0.
fn block_with(name: &str, body: &str) -> String {
    format!("0\nBLOCK\n8\n0\n2\n{name}\n70\n2\n10\n0\n20\n0\n30\n0\n3\n{name}\n{body}0\nENDBLK\n8\n0\n")
}

/// Entities of every block and every layout, as (layer, attribute layers).
fn block_and_paper_layers(d: &Drawing) -> Vec<(String, Vec<Option<String>>)> {
    let ents = d.blocks.values().flat_map(|b| b.entities.iter()).chain(d.layouts.iter().flat_map(|l| l.entities.iter()));
    ents.map(|e| {
        let attribs = match &e.kind {
            EntityKind::Insert(i) => i.attribs.iter().map(|a| a.props.layer.clone()).collect(),
            _ => Vec::new(),
        };
        (e.common.layer.clone(), attribs)
    })
    .collect()
}

fn check_layer_kept(dxf: &str, want_entity_layer: &str, want_attrib: Option<&str>) {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = cadcraft_io::read(dxf.as_bytes(), "t.dxf").expect("read");
    assert!(d.layer("ONLYHERE").is_some(), "layer missing from the table after reading");
    for name in ["t.dxf", "t.dwg"] {
        let back = cadcraft_io::read(&cadcraft_io::write(&d, name).expect("write"), name).expect("reopen");
        assert!(back.layer("ONLYHERE").is_some(), "{name}: layer lost");
        let found = block_and_paper_layers(&back);
        let hit = found.iter().any(|(l, a)| l == want_entity_layer && want_attrib.is_none_or(|w| a.iter().any(|x| x.as_deref() == Some(w))));
        assert!(hit, "{name}: entity not on its layer: {found:?}");
    }
}

#[test]
fn layer_only_a_block_definition_entity_names_is_added() {
    check_layer_kept(&blocks_dxf(&block_with("BLK", LINE_ON_ONLYHERE)), "ONLYHERE", None);
}

#[test]
fn layer_only_an_attribute_in_a_block_definition_names_is_added() {
    let blocks = block_with("INNER", "") + &block_with("BLK", INSERT_WITH_ATTRIB_ON_ONLYHERE.replace("BLK", "INNER").as_str());
    check_layer_kept(&blocks_dxf(&blocks), "0", Some("ONLYHERE"));
}

#[test]
fn layer_only_a_paper_space_block_entity_names_is_added() {
    check_layer_kept(&blocks_dxf(&block_with("*Paper_Space", LINE_ON_ONLYHERE)), "ONLYHERE", None);
}

#[test]
fn layer_only_an_attribute_in_a_paper_space_block_names_is_added() {
    let blocks = block_with("BLK", "") + &block_with("*Paper_Space", INSERT_WITH_ATTRIB_ON_ONLYHERE);
    check_layer_kept(&blocks_dxf(&blocks), "0", Some("ONLYHERE"));
}

/// A title block can hide its attribute definitions as objects (ATTDEF group 60) and still show
/// the references' attributes (ATTRIB without 60). Read from such a file, the attributes stay
/// shown; an attribute without visibility of its own hides with its hidden definition (a dynamic
/// block's visibility state); one hidden by itself stays hidden under a shown definition.
#[test]
fn attribute_visibility_over_its_definition_survives_reopening() {
    let shown = AttribProps { visible: Some(true), ..AttribProps::default() };
    let hidden = AttribProps { visible: Some(false), ..AttribProps::default() };
    let (mut d, h) =
        drawing(vec![attrib("OWN", 0.0, shown.clone()), attrib("DEFLAYER", 10.0, AttribProps::default()), attrib("RED", 20.0, hidden.clone())]);
    let blk = Arc::make_mut(d.blocks.get_mut("TAGS").expect("block"));
    for def in [Handle(0x100), Handle(0x101)] {
        assert!(blk.entities.modify(def, |e| e.common.visible = false));
    }
    let a = reopened_attribs(&d, h);
    assert_eq!(a.iter().map(|a| a.props.visible).collect::<Vec<_>>(), [Some(true), None, Some(false)]);
    // Drawn as AutoCAD shows them: OWN only (DEFLAYER hides with its definition, RED by itself).
    let shown_by = |a: &Attrib, def_visible: bool| a.props.over(&Common { visible: def_visible, ..Common::default() }).visible;
    assert_eq!([shown_by(&a[0], false), shown_by(&a[1], false), shown_by(&a[2], true)], [true, false, false]);
}
