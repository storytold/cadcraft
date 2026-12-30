//! XREF Bind, Insert type: the drawing's own block replaces the xref's block of the same name, but
//! not an unnamed one (`*U1`, `*D1`), one named like an attached xref, or where a block would then
//! insert itself.

use std::path::Path;
use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Drawing, Entity, EntityKind, Insert};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn save(d: &Drawing, path: &Path) {
    std::fs::write(path, cadcraft_io::write(d, path).unwrap()).unwrap();
}

/// A drawing whose objects show `size`: an array of lines whose items were replaced with circles, a
/// circle, a dimension and a block Part. The first two circles are one larger, to tell them from the
/// array's lines. Another size gives other blocks with the same names.
fn drawing(size: i32) -> Drawing {
    let mut s = Session::new();
    let line = run(&mut s, "line", json!({ "points": [[0, 0], [size, 0]] }));
    let array = run(&mut s, "arrayrect", json!({ "handles": line["handles"], "cols": 2, "rows": 1, "colSpacing": 50, "rowSpacing": 50 }));
    let circle = run(&mut s, "circle", json!({ "center": [0, 20], "radius": size + 1 }));
    let items = [[0, 0, 0], [1, 0, 0]];
    run(&mut s, "arrayedit", json!({ "handle": array["handle"], "replace": { "handles": [circle["handle"]], "items": items } }));
    run(&mut s, "dimlinear", json!({ "p1": [0, 0], "p2": [size, 0], "at": [1, 30] }));
    let part = run(&mut s, "circle", json!({ "center": [0, 0], "radius": size }));
    run(&mut s, "block", json!({ "name": "Part", "handles": [part["handle"]], "base": [0, 0] }));
    s.doc().unwrap().clone()
}

/// The sizes `e` shows: line lengths, radii and the numbers in a dimension's picture.
fn sizes(d: &Drawing, e: &Entity) -> Vec<f64> {
    let inside = |name: &str| -> Vec<f64> {
        let b = d.block(name).unwrap_or_else(|| panic!("no block {name}"));
        b.entities.iter().flat_map(|e| sizes(d, e)).collect()
    };
    match &e.kind {
        EntityKind::Line(l) => vec![(l.b - l.a).len().round()],
        EntityKind::Circle(c) => vec![c.radius.round()],
        EntityKind::Insert(i) => inside(&i.block),
        EntityKind::Dimension(dm) => match &dm.block {
            Some(b) => {
                let picture = &d.block(b).unwrap_or_else(|| panic!("no block {b}")).entities;
                picture.iter().filter_map(|e| if let EntityKind::MText(m) = &e.kind { m.contents.parse().ok() } else { None }).collect()
            }
            None => vec![dm.measurement.round()],
        },
        _ => Vec::new(),
    }
}

/// What each object of the drawing shows.
fn shown(s: &Session) -> Vec<Vec<f64>> {
    let d = s.doc().unwrap();
    d.model.iter().map(|e| sizes(d, e)).collect()
}

#[test]
fn the_insert_type_keeps_the_xrefs_unnamed_blocks() {
    crate::refedit_xref::hooks();
    cadcraft_io::dwg_worker::allow_in_process();
    let dir = TempDir::new("xref-insert-unnamed");
    save(&drawing(3), &dir.join("site.dxf"));
    for ext in ["dxf", "dwg"] {
        let path = dir.join(format!("host.{ext}"));
        save(&drawing(7), &path);
        let mut s = Session::new();
        run(&mut s, "open", json!({ "path": path.to_string_lossy() }));
        let site = run(&mut s, "xattach", json!({ "path": "site.dxf" }))["handle"].clone();
        let before = shown(&s);
        let host = vec![vec![8.0, 8.0], vec![8.0], vec![7.0], vec![7.0]];
        assert_eq!(before, [host.clone(), vec![vec![4.0, 4.0, 4.0, 3.0, 3.0]]].concat(), "{ext}");
        // Part is the drawing's own; the rest stays the xref's.
        let bound = [host, vec![vec![4.0, 4.0, 4.0, 3.0, 7.0]]].concat();

        let bind = json!({ "option": "bind", "names": "site", "insert": true });
        run(&mut s, "-xref", bind.clone());
        assert_eq!(shown(&s), bound, "{ext}");
        run(&mut s, "undo", json!({}));
        assert_eq!(shown(&s), before, "{ext}: undone");
        run(&mut s, "-xref", bind);
        run(&mut s, "qsave", json!({}));
        let mut reopened = Session::new();
        run(&mut reopened, "open", json!({ "path": path.to_string_lossy() }));
        assert_eq!(shown(&reopened), bound, "{ext}: reopened");

        // The array goes back to its own source, which no item names. (A DWG save can give unnamed
        // blocks other numbers, which this name doesn't follow.)
        let again = (ext == "dxf").then_some(&mut reopened);
        for s in std::iter::once(&mut s).chain(again) {
            let parts = run(s, "explode", json!({ "handles": [site] }));
            run(s, "arrayedit", json!({ "handle": parts["handles"][0], "reset": true }));
            assert_eq!(shown(s)[4], [3.0, 3.0], "{ext}");
        }
    }
}

/// A drawing, as DXF text, of blocks with these names and circles of these radii, and one
/// reference to each.
fn blocks_dxf(blocks: &[(&str, i32)]) -> String {
    let mut text = String::from("0\nSECTION\n2\nBLOCKS\n");
    for (name, radius) in blocks {
        text += &format!("0\nBLOCK\n8\n0\n2\n{name}\n70\n0\n10\n0\n20\n0\n0\nCIRCLE\n8\n0\n10\n0\n20\n0\n40\n{radius}\n0\nENDBLK\n8\n0\n");
    }
    text += "0\nENDSEC\n0\nSECTION\n2\nENTITIES\n";
    for (name, _) in blocks {
        text += &format!("0\nINSERT\n8\n0\n2\n{name}\n10\n0\n20\n0\n");
    }
    text + "0\nENDSEC\n0\nEOF\n"
}

/// Binds an xref with the blocks `xref` into a drawing with the blocks `host`; every reference
/// shows what it showed before, also after undo and in the saved file.
fn bind_keeps(host: &[(&str, i32)], xref: &[(&str, i32)]) {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("xref-bind-names");
    std::fs::write(dir.join("site.dxf"), blocks_dxf(xref)).unwrap();
    for insert in [true, false] {
        let path = dir.join("host.dxf");
        std::fs::write(&path, blocks_dxf(host)).unwrap();
        let mut s = Session::new();
        run(&mut s, "open", json!({ "path": path.to_string_lossy() }));
        run(&mut s, "xattach", json!({ "path": "site.dxf" }));
        let sizes_of = |blocks: &[(&str, i32)]| blocks.iter().map(|(_, r)| f64::from(*r)).collect::<Vec<_>>();
        let before: Vec<Vec<f64>> = sizes_of(host).into_iter().map(|r| vec![r]).chain([sizes_of(xref)]).collect();
        assert_eq!(shown(&s), before);
        let bind = json!({ "option": "bind", "names": "site", "insert": insert });
        run(&mut s, "-xref", bind.clone());
        assert_eq!(shown(&s), before, "insert: {insert}");
        run(&mut s, "undo", json!({}));
        assert_eq!(shown(&s), before, "insert: {insert}, undone");
        run(&mut s, "-xref", bind);
        run(&mut s, "qsave", json!({}));
        let mut reopened = Session::new();
        run(&mut reopened, "open", json!({ "path": path.to_string_lossy() }));
        assert_eq!(shown(&reopened), before, "insert: {insert}, reopened");
    }
}

/// Reading gives a block without a name one that names its handle at most.
#[test]
fn bind_keeps_a_block_without_a_name() {
    bind_keeps(&[("", 7)], &[("", 3)]);
}

#[test]
fn bind_keeps_unnamed_blocks_whose_names_differ_only_in_case() {
    bind_keeps(&[("*U1", 7)], &[("*U1", 3), ("*u1", 4)]);
    bind_keeps(&[("Plan", 7)], &[("*U1", 3), ("*u1", 4)]);
    // Only the first spelling reads as the name given to a block without one.
    bind_keeps(&[("Plan", 7)], &[("A$TD_AUDIT_GENERATED_(1)", 3), ("A$td_audit_generated_(1)", 4)]);
}

/// Binds xref `name` alone with the Insert type, as the palette does.
fn insert_one(s: &mut Session, name: &str) {
    run(s, "-xref", json!({ "option": "bind", "names": name, "exact": true, "insert": true }));
}

/// Panics on a block that inserts itself, directly or through others.
fn assert_no_cycle(d: &Drawing) {
    fn walk<'a>(d: &'a Drawing, name: &str, path: &mut Vec<&'a str>) {
        let Some(b) = d.block(name) else { return };
        assert!(!path.contains(&b.name.as_str()), "cycle at {} after {path:?}", b.name);
        path.push(&b.name);
        for e in b.entities.iter() {
            if let EntityKind::Insert(i) = &e.kind {
                walk(d, &i.block, path);
            }
        }
        path.pop();
    }
    for name in d.blocks.keys() {
        walk(d, name, &mut Vec::new());
    }
}

/// Saves the drawing and opens it again.
fn reopen(s: &mut Session, path: &Path) -> Session {
    run(s, "qsave", json!({}));
    let mut reopened = Session::new();
    run(&mut reopened, "open", json!({ "path": path }));
    reopened
}

#[test]
fn insert_binds_xrefs_named_like_each_others_blocks_one_at_a_time() {
    crate::refedit_xref::hooks();
    for order in [["site", "road"], ["road", "site"]] {
        let dir = TempDir::new("xref-insert-successive");
        let path = dir.join("host.dxf");
        std::fs::write(&path, blocks_dxf(&[("Plan", 7)])).unwrap();
        std::fs::write(dir.join("site.dxf"), blocks_dxf(&[("road", 3)])).unwrap();
        std::fs::write(dir.join("road.dxf"), blocks_dxf(&[("site", 4)])).unwrap();
        let mut s = Session::new();
        run(&mut s, "open", json!({ "path": path }));
        for name in ["site", "road"] {
            run(&mut s, "xattach", json!({ "path": format!("{name}.dxf") }));
        }
        let before = shown(&s);
        assert_eq!(before, [vec![7.0], vec![3.0], vec![4.0]]);

        insert_one(&mut s, order[0]);
        assert_no_cycle(s.doc().unwrap());
        assert_eq!(shown(&s), before, "{order:?}");

        // The block bound first is the drawing's own by now: it replaces the other xref's block
        // of its name.
        insert_one(&mut s, order[1]);
        assert_no_cycle(s.doc().unwrap());
        let first = if order[0] == "site" { 3.0 } else { 4.0 };
        let bound = [vec![7.0], vec![first], vec![first]];
        assert_eq!(shown(&s), bound, "{order:?}");
        assert_eq!(shown(&reopen(&mut s, &path)), bound, "{order:?}: reopened");
    }
}

#[test]
fn insert_does_not_reuse_a_drawing_block_that_would_insert_itself() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("xref-insert-host-cycle");
    let path = dir.join("host.dxf");
    std::fs::write(&path, blocks_dxf(&[("Plan", 7)])).unwrap();
    std::fs::write(dir.join("site.dxf"), blocks_dxf(&[("Wrap", 3)])).unwrap();
    std::fs::write(dir.join("road.dxf"), blocks_dxf(&[("site", 4)])).unwrap();
    let mut s = Session::new();
    run(&mut s, "open", json!({ "path": path }));
    // The drawing's Wrap holds xref road, whose block is named like xref site.
    let road = run(&mut s, "xattach", json!({ "path": "road.dxf" }));
    run(&mut s, "block", json!({ "name": "Wrap", "base": [0, 0], "handles": [road["handle"]], "keep": "convert" }));
    run(&mut s, "xattach", json!({ "path": "site.dxf" }));
    assert_eq!(shown(&s), [vec![7.0], vec![4.0], vec![3.0]]);

    // Wrap doesn't lead back to site yet, so it replaces site's block of that name.
    insert_one(&mut s, "site");
    assert_no_cycle(s.doc().unwrap());
    let bound = [vec![7.0], vec![4.0], vec![4.0]];
    assert_eq!(shown(&s), bound);

    // Now site leads through Wrap to road: road's block of that name can't give way to it.
    insert_one(&mut s, "road");
    assert_no_cycle(s.doc().unwrap());
    assert_eq!(shown(&s), bound);
    assert_eq!(shown(&reopen(&mut s, &path)), bound);
}

#[test]
fn insert_does_not_reuse_a_block_that_holds_the_xref() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("xref-insert-holds-root");
    let path = dir.join("host.dxf");
    std::fs::write(&path, blocks_dxf(&[("Plan", 7)])).unwrap();
    // The first xref brings Wrap, the second one's Wrap would hold itself by reusing it.
    std::fs::write(dir.join("site.dxf"), blocks_dxf(&[("Wrap", 3)])).unwrap();
    let mut s = Session::new();
    run(&mut s, "open", json!({ "path": path }));
    let site = run(&mut s, "xattach", json!({ "path": "site.dxf" }));
    run(&mut s, "block", json!({ "name": "Wrap", "base": [0, 0], "handles": [site["handle"]], "keep": "convert" }));
    let before = shown(&s);
    assert_eq!(before, [vec![7.0], vec![3.0]]);

    insert_one(&mut s, "site");
    assert_no_cycle(s.doc().unwrap());
    assert_eq!(shown(&s), before);
    assert_eq!(shown(&reopen(&mut s, &path)), before);
}

#[test]
fn insert_checks_the_exact_reuse_target_before_falling_back_by_case() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("xref-insert-exact-target");
    let path = dir.join("host.dxf");
    for (incoming, wrapper, radius) in [("plan", "Plan", 7.0), ("plan", "plan", 3.0), ("PLAN", "Plan", 3.0), ("PLAN", "plan", 7.0)] {
        std::fs::write(&path, blocks_dxf(&[("Plan", 7), ("plan", 7)])).unwrap();
        std::fs::write(dir.join("site.dxf"), blocks_dxf(&[(incoming, 3)])).unwrap();
        let mut s = Session::new();
        run(&mut s, "open", json!({ "path": path }));
        run(&mut s, "xattach", json!({ "path": "site.dxf" }));
        // Reusing the host definition that holds site would create a cycle.
        let d = s.doc_mut().unwrap();
        let nested = Entity::new(d.new_handle(), EntityKind::Insert(Insert { block: "site".into(), ..Default::default() }));
        Arc::make_mut(d.blocks.get_mut(wrapper).unwrap()).entities.push(nested);

        insert_one(&mut s, "site");
        assert_no_cycle(s.doc().unwrap());
        assert_eq!(shown(&s).last().unwrap().as_slice(), [radius], "{incoming} with site in {wrapper}");
        let reopened = reopen(&mut s, &path);
        assert_no_cycle(reopened.doc().unwrap());
        assert_eq!(shown(&reopened), shown(&s));
    }
}

/// Keeping the xref's Wrap brings its reference to Inner back, which closes another loop.
#[test]
fn insert_checks_a_kept_blocks_references_for_loops_too() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("xref-insert-nested-loops");
    let path = dir.join("host.dxf");
    std::fs::write(&path, blocks_dxf(&[("Plan", 7)])).unwrap();
    // The xref's Wrap inserts its Inner.
    let mut source = Session::new();
    let circle = run(&mut source, "circle", json!({ "center": [0, 0], "radius": 3 }));
    run(&mut source, "block", json!({ "name": "Inner", "base": [0, 0], "handles": [circle["handle"]], "keep": "convert" }));
    let inner = source.doc().unwrap().model.iter().next().unwrap().handle.hex();
    run(&mut source, "block", json!({ "name": "Wrap", "base": [0, 0], "handles": [inner], "keep": "convert" }));
    save(source.doc().unwrap(), &dir.join("site.dxf"));
    // The drawing's Wrap and Inner each hold the xref.
    let mut s = Session::new();
    run(&mut s, "open", json!({ "path": path }));
    let first = run(&mut s, "xattach", json!({ "path": "site.dxf" }));
    run(&mut s, "block", json!({ "name": "Wrap", "base": [0, 0], "handles": [first["handle"]], "keep": "convert" }));
    let second = run(&mut s, "insert", json!({ "name": "site", "at": [0, 0] }));
    run(&mut s, "block", json!({ "name": "Inner", "base": [0, 0], "handles": [second["handle"]], "keep": "convert" }));
    let before = shown(&s);
    assert_eq!(before, [vec![7.0], vec![3.0], vec![3.0]]);

    insert_one(&mut s, "site");
    assert_no_cycle(s.doc().unwrap());
    assert_eq!(shown(&s), before);
    assert_eq!(shown(&reopen(&mut s, &path)), before);
}

#[test]
fn insert_keeps_blocks_named_like_any_xref_being_bound() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("xref-insert-roots");
    let path = dir.join("host.dxf");
    std::fs::write(&path, blocks_dxf(&[("site$0$site", 7)])).unwrap();
    std::fs::write(dir.join("site.dxf"), blocks_dxf(&[("site", 3), ("ROAD", 4), ("site$1$site", 5)])).unwrap();
    std::fs::write(dir.join("road.dxf"), blocks_dxf(&[("Site", 6)])).unwrap();
    let mut s = Session::new();
    run(&mut s, "open", json!({ "path": path.to_string_lossy() }));
    for name in ["site", "road"] {
        run(&mut s, "xattach", json!({ "path": format!("{name}.dxf") }));
    }
    let before = shown(&s);
    run(&mut s, "-xref", json!({ "option": "bind", "insert": true }));
    // Check for a cycle before following the inserts in shown().
    let d = s.doc().unwrap();
    for root in ["site", "road"] {
        let block = d.block(root).unwrap();
        assert!(block.xref_path.is_none());
        for e in block.entities.iter() {
            let EntityKind::Insert(i) = &e.kind else { panic!("expected an insert") };
            assert!(!i.block.eq_ignore_ascii_case("site") && !i.block.eq_ignore_ascii_case("road"), "{root} inserts {}", i.block);
        }
    }
    assert_eq!(shown(&s), before);
    run(&mut s, "qsave", json!({}));
    let mut reopened = Session::new();
    run(&mut reopened, "open", json!({ "path": path.to_string_lossy() }));
    assert_eq!(shown(&reopened), before);

    // The wrapper and the nested circle block both flatten to sub$0$sub.
    std::fs::write(dir.join("sub.dxf"), blocks_dxf(&[("sub", 11)])).unwrap();
    let mut outer = Session::new();
    let sub = run(&mut outer, "xattach", json!({ "path": dir.join("sub.dxf") }));
    run(&mut outer, "block", json!({ "name": "sub$0$sub", "base": [0, 0], "handles": [sub["handle"]], "keep": "convert" }));
    save(outer.doc().unwrap(), &dir.join("outer.dxf"));
    let mut host = Session::new();
    run(&mut host, "open", json!({ "path": path }));
    run(&mut host, "xattach", json!({ "name": "sub", "path": "outer.dxf" }));
    let before = shown(&host);
    run(&mut host, "-xref", json!({ "option": "bind", "insert": true }));
    run(&mut host, "qsave", json!({}));
    let mut reopened = Session::new();
    run(&mut reopened, "open", json!({ "path": path }));
    let d = reopened.doc().unwrap();
    let mut block = d.block("sub").unwrap();
    let mut seen = std::collections::HashSet::new();
    while let EntityKind::Insert(i) = &block.entities.iter().next().unwrap().kind {
        assert!(seen.insert(&block.name), "cycle at {}", block.name);
        block = d.block(&i.block).unwrap();
    }
    assert_eq!(shown(&reopened), before);
}

#[test]
fn insert_keeps_planned_names_free_during_unnamed_block_numbering() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("xref-insert-planned-names");
    let path = dir.join("host.dxf");
    let root = "z$TD_AUDIT_GENERATED_(x)";
    let unnamed = format!("{root}$0$Part0");
    std::fs::write(&path, blocks_dxf(&[(&unnamed, 7)])).unwrap();
    std::fs::write(dir.join("a.dxf"), blocks_dxf(&[(&unnamed, 99)])).unwrap();
    std::fs::write(dir.join("z.dxf"), blocks_dxf(&[("Part1", 3), ("part1", 4)])).unwrap();
    let mut s = Session::new();
    run(&mut s, "open", json!({ "path": path.to_string_lossy() }));
    run(&mut s, "xattach", json!({ "path": "a.dxf" }));
    run(&mut s, "xattach", json!({ "name": root, "path": "z.dxf" }));
    let before = shown(&s);
    assert_eq!(before, [vec![7.0], vec![99.0], vec![3.0, 4.0]]);
    run(&mut s, "-xref", json!({ "option": "bind", "names": ["a", root], "exact": true, "insert": true }));
    assert_eq!(shown(&s), before);

    run(&mut s, "qsave", json!({}));
    let mut reopened = Session::new();
    run(&mut reopened, "open", json!({ "path": path }));
    assert_eq!(shown(&reopened), before);
}
