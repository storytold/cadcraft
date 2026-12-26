//! WBLOCK gives the written objects new handles: associative dimensions and hatches follow the
//! written copies of their objects, and let go of objects that are not written (#4500).

use cadcraft_engine::Session;
use cadcraft_engine::assoc::def_point;
use cadcraft_engine::doc::{Block, Dimension, Drawing, EntityKind, Handle, Hatch};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

fn session() -> Session {
    crate::refedit_xref::hooks();
    cadcraft_io::dwg_worker::allow_in_process();
    let mut s = Session::new();
    s.new_drawing(true);
    s
}

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Value {
    s.execute("line", &json!({ "points": [a, b] })).unwrap()["handles"][0].clone()
}

/// An aligned dimension between the far ends of two lines, and the lines: first, dimension, second.
fn dimensioned_lines(s: &mut Session) -> [Value; 3] {
    let first = line(s, [0.0, 0.0], [0.0, 5.0]);
    let second = line(s, [10.0, 0.0], [10.0, 20.0]);
    let dim = s.execute("dimaligned", &json!({ "p1": [0, 5], "p2": [10, 20], "at": [2, 18] })).unwrap()["handle"].clone();
    let h = Handle::parse_hex(dim.as_str().unwrap()).unwrap();
    let EntityKind::Dimension(dm) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("no dimension") };
    assert_eq!(dm.assoc.len(), 2, "both ends are attached");
    [first, dim, second]
}

/// The drawings that WBLOCK and -WBLOCK write with `params`, as DXF and as DWG.
fn written(s: &mut Session, params: &Value) -> Vec<(String, Drawing)> {
    let dir = TempDir::new("wblock-links");
    let mut out = Vec::new();
    // -WBLOCK last: it erases the objects it writes.
    for (cmd, ext) in [("wblock", "dxf"), ("wblock", "dwg"), ("-wblock", "dxf")] {
        let path = dir.path_str(&format!("part{cmd}.{ext}"));
        let mut p = params.clone();
        p["path"] = json!(path);
        s.execute(cmd, &p).unwrap();
        let d = cadcraft_io::read(&std::fs::read(&path).unwrap(), &path).unwrap();
        out.push((format!("{cmd} {ext}"), d));
    }
    out
}

fn dimension(d: &Drawing) -> &Dimension {
    d.model.iter().find_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm) } else { None }).unwrap()
}

fn hatch(d: &Drawing) -> &Hatch {
    d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap()
}

/// Every attached point of the dimension lies on an end of the line it names.
fn assert_attached(d: &Drawing, points: &[&str], from: &str) {
    let dm = dimension(d);
    let names: Vec<&str> = dm.assoc.iter().map(|a| a.point.as_str()).collect();
    assert_eq!(names, points, "{from}: the attached points");
    for a in &dm.assoc {
        let Some(EntityKind::Line(l)) = d.entity(a.handle).map(|e| &e.kind) else { panic!("{from}: {} names no line", a.point) };
        let p = def_point(dm, &a.point).unwrap().xy();
        assert!(p.dist(l.a.xy()).min(p.dist(l.b.xy())) < 1e-6, "{from}: {} is on another line", a.point);
    }
}

#[test]
fn a_dimension_follows_the_written_lines() {
    let mut s = session();
    let [first, dim, second] = dimensioned_lines(&mut s);
    // The second line comes after the dimension that names it.
    for (from, d) in written(&mut s, &json!({ "handles": [first, dim, second], "base": [3, 4] })) {
        assert_attached(&d, &["p13", "p14"], &from);
    }
}

#[test]
fn a_dimension_in_a_block_written_by_name_follows_its_lines() {
    let mut s = session();
    let [first, dim, second] = dimensioned_lines(&mut s);
    // A definition whose links name its own objects, as one read from a file.
    let doc = s.doc_mut().unwrap();
    let mut part = Block::new("PART");
    for h in [first, dim, second] {
        let h = Handle::parse_hex(h.as_str().unwrap()).unwrap();
        part.entities.push((**doc.entity(h).unwrap()).clone());
        doc.remove_entity(h);
    }
    doc.blocks.insert("PART".into(), std::sync::Arc::new(part));
    for (from, d) in written(&mut s, &json!({ "name": "PART" })) {
        assert_attached(&d, &["p13", "p14"], &from);
    }
}

#[test]
fn a_dimension_lets_go_of_a_line_that_is_not_written() {
    let mut s = session();
    let [first, dim, second] = dimensioned_lines(&mut s);
    // More objects than the drawing had handles, so the old handle of the second line is one of theirs.
    let last = u64::from_str_radix(second.as_str().unwrap(), 16).unwrap();
    let mut handles = vec![first, dim];
    handles.extend((0..=last).map(|i| line(&mut s, [100.0 + i as f64, 0.0], [100.0 + i as f64, 1.0])));
    for (from, d) in written(&mut s, &json!({ "handles": handles })) {
        assert_attached(&d, &["p13"], &from);
    }
}

#[test]
fn a_hatch_follows_the_written_boundary_or_is_unlinked() {
    for missing in [false, true] {
        let mut s = session();
        let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]];
        let mut sides: Vec<Value> = corners.windows(2).map(|c| line(&mut s, c[0], c[1])).collect();
        let h = s.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap()["handle"].clone();
        if missing {
            sides.pop();
        }
        // The hatch first: its boundary comes after it.
        let handles: Vec<Value> = std::iter::once(h).chain(sides).collect();
        for (from, d) in written(&mut s, &json!({ "handles": handles })) {
            let h = hatch(&d);
            let sources: Vec<Handle> = h.loops.iter().flat_map(|l| l.sources.iter().copied()).collect();
            assert_eq!(h.associative, !missing, "{from}");
            assert_eq!(sources.len(), if missing { 0 } else { 4 }, "{from}: its boundary objects");
            assert!(sources.iter().all(|x| d.entity(*x).is_some_and(|e| matches!(e.kind, EntityKind::Line(_)))), "{from}");
        }
    }
}

/// A handle in xdata (group 1005) names the written copy; saved as 0, the link was lost, and
/// -WBLOCK erases the original.
#[test]
fn a_link_in_xdata_follows_the_written_line() {
    let mut s = session();
    // The written copies get other handles than these.
    line(&mut s, [0.0, 0.0], [9.0, 0.0]);
    let [first, second, third] = [1.0, 2.0, 3.0].map(|length| line(&mut s, [0.0, 0.0], [length, 0.0]));
    s.execute("properties.set", &json!({ "handles": [first], "xdata": { "ACME": [[1005, second], [1005, third]] } })).unwrap();
    for (from, d) in written(&mut s, &json!({ "handles": [first, second] })) {
        let length = |h| if let Some(EntityKind::Line(l)) = d.entity(h).map(|e| &e.kind) { Some((l.b - l.a).len().round()) } else { None };
        let linked = d.model.iter().find(|e| length(e.handle) == Some(1.0)).unwrap();
        let named = linked.common.xdata.iter().filter(|t| t.code == 1005).map(|t| length(Handle::parse_hex(&t.value).unwrap()));
        assert_eq!(named.collect::<Vec<_>>(), [Some(2.0), None], "{from}");
    }
}
