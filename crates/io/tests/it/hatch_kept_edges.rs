//! A HATCH boundary loop with elliptic or spline edges is saved as the edges the file gave
//! while the boundary is unedited (#4182). The reader turns such edges into polyline vertices,
//! and the writer wrote every loop as a polyline: the file grew and the edges were no longer
//! curves.

use cadcraft_doc::{Drawing, EntityKind};

/// A cubic Bezier edge from (10, 0) to (0, 0), after a line edge from (0, 0) to (10, 0).
const SPLINE_CONTROL: [[f64; 2]; 4] = [[10.0, 0.0], [8.0, 6.0], [2.0, 6.0], [0.0, 0.0]];
const KNOTS: [f64; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];

fn spline_edge() -> String {
    let mut s = format!("72\n4\n94\n3\n73\n0\n74\n0\n95\n{}\n96\n{}\n", KNOTS.len(), SPLINE_CONTROL.len());
    for k in KNOTS {
        s.push_str(&format!("40\n{k}\n"));
    }
    for p in SPLINE_CONTROL {
        s.push_str(&format!("10\n{}\n20\n{}\n", p[0], p[1]));
    }
    s
}

/// A 2013 DXF with one HATCH whose first loop is a line and a spline, its second a full ellipse.
fn source() -> String {
    let mut s = String::from(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
         0\nHATCH\n5\n100\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nSOLID\n70\n1\n71\n0\n91\n2\n",
    );
    s.push_str("92\n1\n93\n2\n72\n1\n10\n0\n20\n0\n11\n10\n21\n0\n");
    s.push_str(&spline_edge());
    s.push_str("97\n0\n");
    s.push_str("92\n0\n93\n1\n72\n3\n10\n30\n20\n3\n11\n4\n21\n0\n40\n0.5\n50\n0\n51\n360\n73\n1\n97\n0\n");
    s.push_str("75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n");
    s
}

fn save(d: &Drawing) -> String {
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2018), binary: false };
    String::from_utf8(cadcraft_io::write_with(d, "x.dxf", &opts).unwrap()).unwrap()
}

/// The groups of the first HATCH record of a DXF text.
fn hatch_groups(text: &str) -> Vec<(i32, String)> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out = Vec::new();
    let mut inside = false;
    for p in lines.chunks(2).filter(|p| p.len() == 2) {
        let code = p[0].parse::<i32>().unwrap_or(-1);
        if code == 0 {
            if inside {
                break;
            }
            inside = p[1] == "HATCH";
        } else if inside {
            out.push((code, p[1].to_string()));
        }
    }
    out
}

fn values(groups: &[(i32, String)], code: i32) -> Vec<f64> {
    groups.iter().filter(|(c, _)| *c == code).filter_map(|(_, v)| v.parse().ok()).collect()
}

fn edit_hatch(d: &mut Drawing, f: impl FnOnce(&mut cadcraft_doc::Hatch)) {
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).map(|e| e.handle).unwrap();
    d.modify_entity(h, |e| {
        if let EntityKind::Hatch(x) = &mut e.kind {
            f(x);
        }
    })
    .unwrap();
}

#[test]
fn unedited_spline_and_ellipse_loops_stay_edges() {
    let d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    let g = hatch_groups(&save(&d));
    // Edge types in the file's order: line, spline, ellipse; no polyline loop (its group 72 is
    // the bulge flag, then 73 the closed flag, which the edge loops here do not carry).
    assert_eq!(values(&g, 72), vec![1.0, 4.0, 3.0], "edge types as read: {g:?}");
    assert_eq!(values(&g, 96), vec![SPLINE_CONTROL.len() as f64]);
    assert_eq!(values(&g, 40).iter().take(KNOTS.len()).copied().collect::<Vec<_>>(), KNOTS.to_vec());
    let loop_flags = values(&g, 92);
    assert!(loop_flags.iter().all(|f| (*f as i64) & 2 == 0), "no loop is flagged as a polyline: {loop_flags:?}");
    // The spline's control points are the ones read.
    let xs = values(&g, 10);
    for p in SPLINE_CONTROL {
        assert!(xs.contains(&p[0]), "control point x {} kept: {xs:?}", p[0]);
    }
    // The saved edges read back as the same boundary.
    let back = cadcraft_io::read_dxf(save(&d).as_bytes()).unwrap();
    let (a, b): (Vec<_>, Vec<_>) = (
        d.model.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.loops.clone()) } else { None }).collect(),
        back.model.iter().filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.loops.clone()) } else { None }).collect(),
    );
    assert_eq!(a.len(), b.len());
    assert_eq!(a[0].len(), b[0].len());
    for (la, lb) in a[0].iter().zip(&b[0]) {
        assert_eq!(la.vertices.len(), lb.vertices.len());
        for (p, q) in la.vertices.iter().zip(&lb.vertices) {
            assert!(p.p.near(q.p, 1e-9));
        }
    }
}

#[test]
fn an_edited_boundary_is_written_as_polylines() {
    let mut d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    edit_hatch(&mut d, |h| {
        for l in &mut h.loops {
            for v in &mut l.vertices {
                v.p.x += 1.0;
            }
        }
    });
    let g = hatch_groups(&save(&d));
    assert!(!values(&g, 72).contains(&4.0) && !values(&g, 72).contains(&3.0), "no stale edges: {g:?}");
    assert!(values(&g, 92).iter().all(|f| (*f as i64) & 2 != 0), "loops are polylines");
}

#[test]
fn a_polyline_and_line_edge_hatch_keeps_nothing() {
    // The spline edge becomes a line, the ellipse a line: nothing the model cannot hold.
    let text = source()
        .replace(&spline_edge(), "72\n1\n10\n10\n20\n0\n11\n0\n21\n0\n")
        .replace("72\n3\n10\n30\n20\n3\n11\n4\n21\n0\n40\n0.5\n50\n0\n51\n360\n73\n1\n", "72\n1\n10\n30\n20\n3\n11\n4\n21\n0\n");
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    assert!(d.foreign.kept.is_empty(), "no elliptic or spline edge, nothing kept: {:?}", d.foreign.kept);
}

#[test]
fn keeping_edges_leaves_the_version_the_dwg_writer_reads_alone() {
    // `Foreign::version` is what the DWG writer reads as the version of every kept object: a file
    // whose only foreign content is a spline hatch must leave it unset, as before.
    let d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    assert!(!d.foreign.kept.is_empty(), "the edges are kept");
    assert_eq!(d.foreign.version, None, "the version the DWG writer reads is not set for them");
    assert_eq!(d.foreign.kept_version.as_deref(), Some("AC1027"), "the kept edges have their own");
}

#[test]
fn kept_edges_do_not_go_to_an_older_version_than_the_file() {
    // The file is AC1027 (2013): a 2010 file gets the loops as polylines.
    let d = cadcraft_io::read_dxf(source().as_bytes()).unwrap();
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2010), binary: false };
    let text = String::from_utf8(cadcraft_io::write_with(&d, "x.dxf", &opts).unwrap()).unwrap();
    let g = hatch_groups(&text);
    assert!(!g.is_empty(), "the hatch is written");
    assert!(!values(&g, 72).contains(&4.0) && !values(&g, 72).contains(&3.0), "no spline or ellipse edge: {:?}", values(&g, 72));
    assert!(values(&g, 92).iter().all(|f| (*f as i64) & 2 != 0), "loops are polylines");
}

#[test]
fn a_mirrored_hatch_keeps_nothing_in_its_own_plane() {
    // Extrusion (0, 0, -1): the file's edges are in the mirrored plane, the model's are in the
    // plan, so they are not written as read.
    let text = source().replace("230\n1\n", "230\n-1\n");
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    assert!(d.foreign.kept.is_empty(), "nothing kept: {:?}", d.foreign.kept);
    let g = hatch_groups(&save(&d));
    assert!(!values(&g, 72).contains(&4.0), "the spline edge is not written as an edge: {:?}", values(&g, 72));
}

#[test]
fn a_spline_edge_from_before_2010_gets_its_fit_count_in_a_file_that_needs_one() {
    let d = cadcraft_io::read_dxf(source().replace("AC1027", "AC1018").as_bytes()).unwrap();
    let count = |version| {
        let opts = cadcraft_io::SaveOptions { version: Some(version), binary: false };
        let text = String::from_utf8(cadcraft_io::write_with(&d, "x.dxf", &opts).unwrap()).unwrap();
        let g = hatch_groups(&text);
        assert!(values(&g, 72).contains(&4.0), "the spline edge is kept: {g:?}");
        values(&g, 97).len()
    };
    // Both loops count their source objects; from 2010 the spline edge counts its fit points too.
    assert_eq!(count(cadcraft_io::Version::R2007), 2);
    assert_eq!(count(cadcraft_io::Version::R2018), 3);
}

#[test]
fn an_associative_spline_hatch_from_before_2010_keeps_its_source_through_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    // The loop ends in a spline edge with no fit data, then counts its source object, the line 90.
    let line = "0\nLINE\n5\n90\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n10\n20\n0\n11\n0\n21\n0\n";
    let old = source().replace("AC1027", "AC1018");
    let text = old
        .replace("0\nHATCH\n", &format!("{line}0\nHATCH\n"))
        .replace("71\n0\n91\n2\n", "71\n1\n91\n2\n")
        .replace(&format!("{}97\n0\n", spline_edge()), &format!("{}97\n1\n330\n90\n", spline_edge()));
    assert_eq!(text.matches("330\n90\n").count(), 1, "the loop names its source");
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2018), binary: false };
    let dwg = cadcraft_io::write_with(&d, "x.dwg", &opts).unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    let sources: Vec<_> = back
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { h.loops.first().map(|l| l.sources.clone()) } else { None })
        .collect();
    assert_eq!(sources, vec![vec![cadcraft_doc::Handle(0x90)]]);
}

/// The closed polyline loop beside a loop flagged as not closed (92 bit 32).
const OUTLINE: [[f64; 2]; 3] = [[40.0, 40.0], [60.0, 40.0], [60.0, 55.0]];

/// [`source`] with its two loops replaced by `first` and `second`.
fn with_loops(first: &str, second: &str) -> String {
    let s = source();
    let (head, rest) = s.split_once("92\n1\n").unwrap();
    let tail = &rest[rest.find("75\n0\n").unwrap()..];
    format!("{head}{first}{second}{tail}")
}

fn has_outline(d: &Drawing) -> bool {
    d.model.iter().any(|e| {
        let EntityKind::Hatch(h) = &e.kind else { return false };
        h.loops.iter().any(|l| l.vertices.len() == OUTLINE.len() && l.vertices.iter().zip(OUTLINE).all(|(v, p)| v.p.x == p[0] && v.p.y == p[1]))
    })
}

// A reader may leave a loop flagged as not closed out of the model, and the loops kept by their
// place in the file would then land on others: such a hatch is written from the model.
#[test]
fn an_open_loop_before_a_closed_one_keeps_no_edges() {
    cadcraft_io::dwg_worker::allow_in_process();
    let open = format!("92\n33\n93\n1\n{}97\n0\n", spline_edge());
    let mut closed = format!("92\n2\n72\n0\n73\n1\n93\n{}\n", OUTLINE.len());
    for p in OUTLINE {
        closed.push_str(&format!("10\n{}\n20\n{}\n", p[0], p[1]));
    }
    closed.push_str("97\n0\n");
    let d = cadcraft_io::read_dxf(with_loops(&open, &closed).as_bytes()).unwrap();
    assert!(has_outline(&d), "the outline is read");
    let text = save(&d);
    let g = hatch_groups(&text);
    assert!(!values(&g, 72).contains(&4.0), "no spline edge is written: {g:?}");
    assert!(has_outline(&cadcraft_io::read_dxf(text.as_bytes()).unwrap()), "the outline is saved: {g:?}");
    let opts = cadcraft_io::SaveOptions { version: Some(cadcraft_io::Version::R2018), binary: false };
    let dwg = cadcraft_io::write_with(&d, "x.dwg", &opts).unwrap();
    assert!(has_outline(&cadcraft_io::read(&dwg, "x.dwg").unwrap()), "the outline is saved to DWG");
}

#[test]
fn an_open_loop_after_a_closed_spline_loop_keeps_no_edges() {
    let closed = format!("92\n1\n93\n2\n72\n1\n10\n0\n20\n0\n11\n10\n21\n0\n{}97\n0\n", spline_edge());
    let open = "92\n34\n72\n0\n73\n0\n93\n2\n10\n20\n20\n20\n10\n25\n20\n20\n97\n0\n";
    let d = cadcraft_io::read_dxf(with_loops(&closed, open).as_bytes()).unwrap();
    let text = save(&d);
    let g = hatch_groups(&text);
    assert!(!g.is_empty(), "the hatch is written");
    assert!(!values(&g, 72).contains(&4.0), "no spline edge is kept: {g:?}");
    let back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    assert_same_loop(&loops(&d)[0], &loops(&back)[0]);
}

/// The boundary loops of the drawing's first hatch.
fn loops(d: &Drawing) -> Vec<cadcraft_doc::HatchLoop> {
    d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.loops.clone()) } else { None }).unwrap()
}

fn assert_same_loop(a: &cadcraft_doc::HatchLoop, b: &cadcraft_doc::HatchLoop) {
    assert_eq!(a.vertices.len(), b.vertices.len());
    for (p, q) in a.vertices.iter().zip(&b.vertices) {
        assert!(p.p.near(q.p, 1e-9), "{:?} is saved as {:?}", p.p, q.p);
    }
}

#[test]
fn a_record_cut_off_after_a_spline_loop_lends_no_edges_to_the_next_of_its_handle() {
    let source = source();
    let (before, record) = source.split_once("0\nHATCH\n").unwrap();
    let (common, _) = record.split_once("91\n2\n").unwrap();
    let tail = &record[record.find("75\n0\n").unwrap()..];
    // The first record counts two loops and ends after one; the second, of the same handle, is a
    // triangle.
    let cut = format!("0\nHATCH\n{common}91\n2\n92\n1\n93\n2\n72\n1\n10\n0\n20\n0\n11\n10\n21\n0\n{}97\n0\n", spline_edge());
    let mut whole = format!("0\nHATCH\n{common}91\n1\n92\n2\n72\n0\n73\n1\n93\n{}\n", OUTLINE.len());
    for p in OUTLINE {
        whole.push_str(&format!("10\n{}\n20\n{}\n", p[0], p[1]));
    }
    whole.push_str("97\n0\n");
    let d = cadcraft_io::read_dxf(format!("{before}{cut}{whole}{tail}").as_bytes()).unwrap();
    assert!(has_outline(&d), "the triangle is read");
    let text = save(&d);
    assert!(has_outline(&cadcraft_io::read_dxf(text.as_bytes()).unwrap()), "the triangle is saved: {:?}", hatch_groups(&text));
}

#[test]
fn a_mirrored_extrusion_after_the_loops_keeps_no_edges() {
    let text = source().replace("210\n0\n220\n0\n230\n1\n", "").replace("75\n0\n", "210\n0\n220\n0\n230\n-1\n75\n0\n");
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    assert!(d.foreign.kept.is_empty(), "nothing kept: {:?}", d.foreign.kept);
    let saved = save(&d);
    let back = cadcraft_io::read_dxf(saved.as_bytes()).unwrap();
    let (a, b) = (loops(&d), loops(&back));
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert_same_loop(x, y);
    }
}

/// A HATCH record of handle 100 whose one loop is `boundary` (from its 92 on).
fn one_loop_hatch(boundary: &str) -> String {
    format!(
        "0\nHATCH\n5\n100\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n2\nSOLID\n70\n1\n71\n0\n91\n1\n{boundary}97\n0\n75\n0\n76\n1\n98\n0\n"
    )
}

fn spline_loop() -> String {
    format!("92\n1\n93\n2\n72\n1\n10\n0\n20\n0\n11\n10\n21\n0\n{}", spline_edge())
}

fn outline_loop() -> String {
    let mut s = format!("92\n2\n72\n0\n73\n1\n93\n{}\n", OUTLINE.len());
    for p in OUTLINE {
        s.push_str(&format!("10\n{}\n20\n{}\n", p[0], p[1]));
    }
    s
}

/// A 2013 DXF with a block B holding `inside`, inserted once; `outside` precedes the block in the
/// BLOCKS section, in no BLOCK ... ENDBLK pair.
fn in_block(outside: &str, inside: &str) -> String {
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n0\nENDSEC\n0\nSECTION\n2\nBLOCKS\n{outside}\
         0\nBLOCK\n2\nB\n70\n0\n10\n0\n20\n0\n30\n0\n{inside}0\nENDBLK\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nINSERT\n5\n200\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n2\nB\n10\n0\n20\n0\n0\nENDSEC\n0\nEOF\n"
    )
}

fn block_has_outline(d: &Drawing) -> bool {
    d.block("B").unwrap().entities.iter().any(|e| {
        let EntityKind::Hatch(h) = &e.kind else { return false };
        h.loops.iter().any(|l| l.vertices.len() == OUTLINE.len() && l.vertices.iter().zip(OUTLINE).all(|(v, p)| v.p.x == p[0] && v.p.y == p[1]))
    })
}

#[test]
fn a_spline_hatch_in_a_block_keeps_its_edges() {
    let d = cadcraft_io::read_dxf(in_block("", &one_loop_hatch(&spline_loop())).as_bytes()).unwrap();
    let g = hatch_groups(&save(&d));
    assert!(values(&g, 72).contains(&4.0), "the spline edge is kept: {g:?}");
}

// The reader passes over a record outside every BLOCK, so the hatch of that handle is the
// block's: it must not take the other record's edges.
#[test]
fn a_record_outside_every_block_lends_no_edges_to_the_blocks_hatch() {
    let text = in_block(&one_loop_hatch(&spline_loop()), &one_loop_hatch(&outline_loop()));
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    assert!(block_has_outline(&d), "the triangle is read");
    let saved = save(&d);
    assert!(block_has_outline(&cadcraft_io::read_dxf(saved.as_bytes()).unwrap()), "the triangle is saved: {:?}", hatch_groups(&saved));
}

// The reader takes a record's first handle, also one inside an application group.
#[test]
fn a_handle_inside_an_application_group_lends_no_edges_across_records() {
    let first = one_loop_hatch(&outline_loop()).replacen("5\n100\n", "102\n{APP\n5\n100\n102\n}\n5\n300\n", 1);
    let second = one_loop_hatch(&spline_loop());
    let text = source();
    let (before, record) = text.split_once("0\nHATCH\n").unwrap();
    let tail = &record[record.find("0\nENDSEC\n").unwrap()..];
    let d = cadcraft_io::read_dxf(format!("{before}{first}{second}{tail}").as_bytes()).unwrap();
    assert!(has_outline(&d), "the triangle is read");
    let saved = save(&d);
    assert!(has_outline(&cadcraft_io::read_dxf(saved.as_bytes()).unwrap()), "the triangle is saved");
}

// The reader brings a tilted hatch into plan, so its loops are not the record's.
#[test]
fn a_tilted_hatch_keeps_no_edges_and_reloads_as_read() {
    let text = source().replace("210\n0\n220\n0\n230\n1\n", "210\n0.6\n220\n0\n230\n0.8\n");
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    assert!(d.foreign.kept.is_empty(), "nothing kept: {:?}", d.foreign.kept);
    let back = cadcraft_io::read_dxf(save(&d).as_bytes()).unwrap();
    let (a, b) = (loops(&d), loops(&back));
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert_same_loop(x, y);
    }
}

// Two blocks' hatches with one handle: the second is renumbered and keeps its own edges.
#[test]
fn a_hatch_renumbered_for_its_handle_keeps_its_own_edges() {
    let first = one_loop_hatch(&spline_loop());
    let second = first.replace("10\n8\n20\n6\n", "10\n8\n20\n9\n");
    assert_ne!(first, second, "the second spline differs");
    let blocks = format!("{first}0\nENDBLK\n0\nBLOCK\n2\nC\n70\n0\n10\n0\n20\n0\n30\n0\n{second}");
    let d = cadcraft_io::read_dxf(in_block("", &blocks).as_bytes()).unwrap();
    let saved = save(&d);
    let back = cadcraft_io::read_dxf(saved.as_bytes()).unwrap();
    for block in ["B", "C"] {
        let loops = |d: &Drawing| {
            let found =
                d.block(block).unwrap().entities.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.loops.clone()) } else { None });
            found.unwrap()
        };
        assert_same_loop(&loops(&d)[0], &loops(&back)[0]);
    }
    let edge_hatches = saved.split("\nHATCH").skip(1).filter(|r| values(&hatch_groups(&format!("0\nHATCH{r}")), 72).contains(&4.0)).count();
    assert_eq!(edge_hatches, 2, "both keep their spline edge");
}

/// [`source`] read after `edges` took the place of the spline edge of its first loop, which then
/// counts `count` edges.
fn with_edges(count: usize, edges: &str) -> Drawing {
    let text = source().replacen("93\n2\n", &format!("93\n{count}\n"), 1).replace(&spline_edge(), edges);
    assert_ne!(text, source(), "the edges are patched in");
    cadcraft_io::read_dxf(text.as_bytes()).unwrap()
}

/// The first hatch's first loop is written from the model: no spline edge is in the saved record.
fn assert_from_model(d: &Drawing, why: &str) {
    let g = hatch_groups(&save(d));
    assert!(!g.is_empty(), "the hatch is written");
    assert!(!values(&g, 72).contains(&4.0), "{why}: {g:?}");
}

// An arc or ellipse edge without its direction (73) makes the reader take the next group for it,
// here the loop's source count: the edges as read are not the record's.
#[test]
fn an_edge_that_swallows_the_source_count_keeps_no_edges() {
    let arc = "72\n2\n10\n0\n20\n5\n40\n5\n50\n270\n51\n90\n";
    let ellipse = "72\n3\n10\n0\n20\n5\n11\n5\n21\n0\n40\n0.5\n50\n0\n51\n180\n";
    for last in [arc, ellipse] {
        let d = with_edges(3, &format!("{}{last}", spline_edge()));
        assert_from_model(&d, "the source count would be written twice");
    }
}

#[test]
fn an_edge_of_a_type_the_reader_does_not_read_keeps_no_edges() {
    let d = with_edges(3, &format!("{}72\n5\n", spline_edge()));
    assert_from_model(&d, "the model lacks an edge");
}

#[test]
fn a_spline_with_more_points_than_it_counts_keeps_no_edges() {
    let d = with_edges(2, &format!("{}10\n50\n20\n50\n", spline_edge()));
    assert_from_model(&d, "the model lacks a point");
}

#[test]
fn a_spline_without_fit_points_keeps_its_tangents() {
    let d = with_edges(2, &format!("{}97\n0\n12\n1\n22\n0\n13\n1\n23\n0\n", spline_edge()));
    let g = hatch_groups(&save(&d));
    assert!(values(&g, 72).contains(&4.0), "the spline edge is kept: {g:?}");
    assert!(g.iter().any(|(c, _)| *c == 12) && g.iter().any(|(c, _)| *c == 13), "both tangents are kept: {g:?}");
}

#[test]
fn a_fit_count_goes_before_an_end_tangent_without_a_start_one() {
    let old = source().replace("AC1027", "AC1018").replace(&spline_edge(), &format!("{}13\n1\n23\n0\n", spline_edge()));
    let d = cadcraft_io::read_dxf(old.as_bytes()).unwrap();
    let g = hatch_groups(&save(&d));
    let tangent = g.iter().position(|(c, _)| *c == 13).unwrap_or_else(|| panic!("the tangent is kept: {g:?}"));
    assert_eq!(g[tangent - 1], (97, "0".to_string()), "{g:?}");
}

// From 2010 a spline edge counts its fit points, 0 included, also when another edge follows.
#[test]
fn a_spline_without_fit_points_before_another_edge_is_kept() {
    let line = "72\n1\n10\n0\n20\n0\n11\n0\n21\n0\n";
    let d = with_edges(3, &format!("{}97\n0\n{line}", spline_edge()));
    let g = hatch_groups(&save(&d));
    assert!(values(&g, 72).contains(&4.0), "the spline edge is kept: {g:?}");
}

/// Two line edges closing the loop's own first one (0,0 to 10,0) into a triangle, then a cubic
/// spline edge with these knots and control points, away from the triangle.
fn triangle_and_spline(knots: &[i32], control: &[[i32; 2]]) -> String {
    let line = |a: [i32; 2], b: [i32; 2]| format!("72\n1\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a[0], a[1], b[0], b[1]);
    let mut s = format!("{}{}", line([10, 0], [0, 10]), line([0, 10], [0, 0]));
    s.push_str(&format!("72\n4\n94\n3\n73\n0\n74\n0\n95\n{}\n96\n{}\n", knots.len(), control.len()));
    for k in knots {
        s.push_str(&format!("40\n{k}\n"));
    }
    for p in control {
        s.push_str(&format!("10\n{}\n20\n{}\n", p[0], p[1]));
    }
    s
}

// The control points close but the unclamped curve does not: the model leaves the edge out.
#[test]
fn a_spline_left_out_though_its_control_points_close_keeps_no_edges() {
    let edges = triangle_and_spline(&[0, 1, 2, 3, 4, 5, 6, 7], &[[20, 0], [25, 5], [30, 0], [20, 0]]);
    assert_from_model(&with_edges(4, &edges), "the model lacks the spline");
}

// A periodic curve closes though its control points do not: it is a loop of its own.
#[test]
fn a_closed_spline_with_open_control_points_is_kept() {
    let (a, b, c) = ([20, 0], [30, 0], [25, 8]);
    let edges = triangle_and_spline(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], &[a, b, c, a, b, c]);
    let g = hatch_groups(&save(&with_edges(4, &edges)));
    assert!(values(&g, 72).contains(&4.0), "the spline edge is kept: {g:?}");
}
