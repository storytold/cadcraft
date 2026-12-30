//! A name with a `|` belongs to an xref only when the drawing has that xref (#5528): a DWG can
//! keep blocks such as `*U|REF` after the xref itself is gone, and nothing but the file brings
//! them back.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cadcraft_doc::*;
use cadcraft_geom::Vec3;
use cadcraft_io::{read, write};

const DOOR: &str = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nGONE|Door\n70\n0\n10\n0\n20\n0\n30\n0\n3\nGONE|Door\n1\n\n\
0\nLINE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n10\n21\n10\n31\n0\n0\nENDBLK\n8\n0\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\n0\n2\nGONE|Door\n10\n0\n20\n0\n30\n0\n0\nENDSEC\n0\nEOF\n";

/// Every object of a file needs a handle of its own.
fn entity(kind: EntityKind) -> Entity {
    static NEXT: AtomicU64 = AtomicU64::new(0x900);
    Entity::new(Handle(NEXT.fetch_add(1, Ordering::Relaxed)), kind)
}

fn line() -> EntityKind {
    EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 10.0, 0.0) })
}

fn insert(block: &str) -> EntityKind {
    EntityKind::Insert(Insert {
        block: block.into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    })
}

fn block(d: &mut Drawing, name: &str, xref_path: Option<&str>, status: XrefStatus) {
    let mut b = Block::new(name);
    b.anonymous = name.starts_with('*');
    b.xref_path = xref_path.map(Into::into);
    b.xref_status = status;
    b.entities.push(entity(line()));
    d.blocks.insert(name.into(), Arc::new(b));
}

fn saved(d: &Drawing) -> Vec<(&'static str, Drawing)> {
    cadcraft_io::dwg_worker::allow_in_process();
    ["x.dxf", "x.dwg"].map(|name| (name, read(&write(d, name).expect("write"), name).expect("read"))).into()
}

fn has_line(d: &Drawing, name: &str) -> bool {
    d.block(name).is_some_and(|b| b.entities.iter().any(|e| matches!(e.kind, EntityKind::Line(_))))
}

#[test]
fn a_block_named_like_the_symbols_of_an_absent_xref_is_saved() {
    let door = cadcraft_io::read_dxf(DOOR.as_bytes()).expect("read");
    assert!(has_line(&door, "GONE|Door"), "read");
    for (what, back) in saved(&door) {
        assert!(has_line(&back, "GONE|Door"), "{what}: {:?}", back.blocks.keys().collect::<Vec<_>>());
    }
}

#[test]
fn only_the_symbols_of_an_xref_of_the_drawing_are_left_to_it() {
    let mut d = Drawing::new_metric();
    block(&mut d, "SITE", Some("site.dxf"), XrefStatus::Loaded);
    block(&mut d, "PLAN", Some("plan.dxf"), XrefStatus::Unloaded);
    block(&mut d, "Lost", Some("lost.dxf"), XrefStatus::NotFound);
    // A local block is not an xref, whatever is named after it.
    block(&mut d, "Room", None, XrefStatus::default());
    for name in ["SITE|Tree", "site|Bush", "SITE|DETAIL|Bolt", "PLAN|Tree", "Lost|Tree"] {
        block(&mut d, name, None, XrefStatus::default());
    }
    let own = ["GONE|Door", "Room|Chair", "*U|REF", "*D|REF"];
    for name in own {
        block(&mut d, name, None, XrefStatus::default());
    }
    for name in ["SITE", "PLAN", "Lost", "GONE|Door", "Room|Chair", "*U|REF"] {
        d.add(&Space::Model, Common::default(), insert(name)).expect("insert");
    }
    let dimension = Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(10.0, 5.0, 0.0),
        text_mid: Vec3::new(5.0, 5.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(10.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "GONE|Arch".into(),
        measurement: 10.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("*D|REF".into()),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dimension)).expect("dimension");
    for prefix in ["SITE", "GONE"] {
        d.linetypes.push(Linetype { name: format!("{prefix}|Dashed"), ..Linetype::continuous() });
        d.text_styles.push(TextStyle { name: format!("{prefix}|Notes"), ..TextStyle::default() });
        d.dim_styles.push(DimStyle { name: format!("{prefix}|Arch"), ..DimStyle::default() });
    }
    let dashed = Common { linetype: "GONE|Dashed".into(), ..Common::default() };
    d.add(&Space::Model, dashed, line()).expect("line");

    for (what, back) in saved(&d) {
        let blocks: Vec<_> = back.blocks.keys().collect();
        for name in own {
            assert!(has_line(&back, name), "{what}: {name} is the drawing's own: {blocks:?}");
        }
        for name in ["SITE", "PLAN", "Lost"] {
            assert!(back.block(name).is_some_and(|b| b.xref_path.is_some() && b.entities.is_empty()), "{what}: xref {name}");
        }
        for name in ["SITE|Tree", "site|Bush", "SITE|DETAIL|Bolt", "PLAN|Tree", "Lost|Tree"] {
            assert!(back.block(name).is_none(), "{what}: {name} comes from its xref: {blocks:?}");
        }
        for e in back.model.iter() {
            let used = match &e.kind {
                EntityKind::Insert(i) => Some(&i.block),
                EntityKind::Dimension(dm) => dm.block.as_ref(),
                _ => None,
            };
            if let Some(used) = used {
                assert!(back.block(used).is_some(), "{what}: {used} is referenced and missing");
            }
        }
        assert!(back.model.iter().any(|e| e.common.linetype == "GONE|Dashed"), "{what}: the line keeps its linetype");
        let has = |name: &str| {
            (
                back.linetypes.iter().any(|t| t.name == format!("{name}|Dashed")),
                back.text_styles.iter().any(|t| t.name == format!("{name}|Notes")),
                back.dim_styles.iter().any(|t| t.name == format!("{name}|Arch")),
            )
        };
        assert_eq!(has("GONE"), (true, true, true), "{what}: linetype, text style, dimension style");
        assert_eq!(has("SITE"), (false, false, false), "{what}: an xref's styles");
    }
}
