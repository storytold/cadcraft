//! A hatch boundary path the file flags as not closed (group 92 bit 32: its edges are out of order
//! or don't meet) encloses nothing and isn't filled, but a save keeps it, edge by edge: without it
//! the hatch had no boundary left and was gone from other programs.

use cadcraft_doc::{Drawing, EntityKind, Handle, Hatch, Space};
use cadcraft_io::{read_dxf, write_dxf};

type Pairs = Vec<(i32, String)>;

fn line(a: (f64, f64), b: (f64, f64)) -> String {
    format!("72\n1\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a.0, a.1, b.0, b.1)
}

/// A break line's edges: out of order, and with one end that meets nothing.
fn open_edges() -> Vec<String> {
    vec![
        line((0.0, 10.0), (10.0, 10.0)),
        line((10.0, 0.0), (0.0, 0.0)),
        line((10.0, 10.0), (10.0, 0.0)),
        line((-0.5, 10.5), (1.5, 7.0)),
        line((1.5, 7.0), (0.0, 4.0)),
    ]
}

fn path(flags: i64, edges: &[String], sources: &[&str]) -> String {
    let sources: String = std::iter::once(format!("97\n{}\n", sources.len())).chain(sources.iter().map(|s| format!("330\n{s}\n"))).collect();
    format!("92\n{flags}\n93\n{}\n{}{sources}", edges.len(), edges.concat())
}

fn drawing(normal_z: i64, paths: &[String]) -> String {
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
         0\nLINE\n5\n1A0\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n0\n20\n10\n30\n0\n11\n10\n21\n10\n31\n0\n\
         0\nHATCH\n5\n1A1\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n{normal_z}\n\
         2\nSOLID\n70\n1\n71\n1\n91\n{}\n{}75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n",
        paths.len(),
        paths.concat()
    )
}

/// The boundary groups of the one HATCH of a DXF: from the path count (91) to the style (75).
fn boundary(dxf: &str) -> Pairs {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let pairs = lines.as_chunks::<2>().0.iter().map(|[c, v]| (c.parse::<i32>().unwrap(), v.to_string()));
    pairs.skip_while(|(c, v)| (*c, v.as_str()) != (0, "HATCH")).skip_while(|(c, _)| *c != 91).take_while(|(c, _)| *c != 75).collect()
}

/// The numbers of the boundary's groups, checked against `want` within rounding.
fn assert_same(got: &Pairs, want: &Pairs, context: &str) {
    assert_eq!(got.len(), want.len(), "{context}: {got:?}\nwant {want:?}");
    for ((gc, gv), (wc, wv)) in got.iter().zip(want) {
        let same = gc == wc
            && match (gv.parse::<f64>(), wv.parse::<f64>()) {
                (Ok(a), Ok(b)) => (a - b).abs() < 1e-9,
                _ => gv == wv,
            };
        assert!(same, "{context}: {gc}={gv}, want {wc}={wv}");
    }
}

fn hatch(d: &Drawing) -> &Hatch {
    d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).unwrap()
}

#[test]
fn every_edge_of_an_open_path_survives_a_dxf_save() {
    let text = drawing(1, &[path(33, &open_edges(), &["1A0"])]);
    let d = read_dxf(text.as_bytes()).unwrap();
    assert!(hatch(&d).loops.is_empty(), "nothing to fill");
    let first = write_dxf(&d);
    assert_same(&boundary(&first), &boundary(&text), "first save");
    assert_same(&boundary(&write_dxf(&read_dxf(first.as_bytes()).unwrap())), &boundary(&text), "second save");
    // Still linked to its source object.
    assert_eq!(d.model.iter().next().map(|e| e.handle), Some(Handle(0x1A0)));
}

#[test]
fn an_open_path_beside_a_closed_one_survives_and_fills_nothing() {
    let square = [((20.0, 0.0), (21.0, 0.0)), ((21.0, 0.0), (21.0, 1.0)), ((21.0, 1.0), (20.0, 1.0)), ((20.0, 1.0), (20.0, 0.0))];
    let square: Vec<String> = square.into_iter().map(|(a, b)| line(a, b)).collect();
    let d = read_dxf(drawing(1, &[path(33, &open_edges(), &[]), path(17, &square, &[])]).as_bytes()).unwrap();
    assert_eq!(hatch(&d).loops.len(), 1, "only the closed path is filled");
    let got = boundary(&write_dxf(&d));
    assert_eq!(got.first(), Some(&(91, "2".to_string())));
    let open = boundary(&drawing(1, &[path(33, &open_edges(), &[])]))[1..].to_vec();
    let at = got.iter().position(|(c, v)| *c == 92 && v == "33").expect("the open path");
    assert_same(&got[at..].to_vec(), &open, "the open path");
}

/// Arcs, a full circle and a clockwise arc stay arcs; an ellipse is kept as the chords it is read
/// as, the same number at every save.
#[test]
fn curved_edges_of_an_open_path_survive() {
    let arc = |cx: f64, r: f64, a: f64, b: f64, ccw: i64| format!("72\n2\n10\n{cx}\n20\n0\n40\n{r}\n50\n{a}\n51\n{b}\n73\n{ccw}\n");
    let edges = [arc(0.0, 2.0, 30.0, 300.0, 1), arc(10.0, 1.0, 0.0, 360.0, 1), arc(20.0, 3.0, 45.0, 90.0, 0)];
    let text = drawing(1, &[path(32, &edges, &[])]);
    let d = read_dxf(text.as_bytes()).unwrap();
    assert_same(&boundary(&write_dxf(&d)), &boundary(&text), "arcs");

    let ellipse = "72\n3\n10\n0\n20\n0\n11\n4\n21\n0\n40\n0.5\n50\n0\n51\n90\n73\n1\n".to_string();
    let d = read_dxf(drawing(1, &[path(33, &[ellipse, line((9.0, 9.0), (12.0, 9.0))], &[])]).as_bytes()).unwrap();
    let once = boundary(&write_dxf(&d));
    let values = |code: i32| -> Vec<f64> { once.iter().filter(|(c, _)| *c == code).map(|(_, v)| v.parse().unwrap()).collect() };
    let (x, y, ends) = (values(10), values(20), values(21));
    assert!(x.len() > 4 && (x[0] - 4.0).abs() < 1e-9 && y[0].abs() < 1e-9, "the quarter ellipse from 4,0: {x:?}");
    assert!((ends[ends.len() - 2] - 2.0).abs() < 1e-9, "to 0,2: {ends:?}");
    assert_eq!(x.last(), Some(&9.0), "then the line");
    // The points don't multiply at each save.
    assert_same(&boundary(&write_dxf(&read_dxf(write_dxf(&d).as_bytes()).unwrap())), &once, "second save");
}

#[test]
fn an_open_polyline_path_survives() {
    let polyline = "92\n35\n72\n0\n73\n0\n93\n3\n10\n0\n20\n0\n10\n5\n20\n0\n10\n5\n20\n5\n97\n0\n".to_string();
    let text = drawing(1, &[polyline]);
    let d = read_dxf(text.as_bytes()).unwrap();
    assert!(hatch(&d).loops.is_empty());
    assert_same(&boundary(&write_dxf(&d)), &boundary(&text), "polyline");
}

/// The open path follows its hatch: when it is moved, and out of a mirrored plane.
#[test]
fn an_open_path_moves_with_its_hatch() {
    let mut d = read_dxf(drawing(-1, &[path(33, &open_edges(), &[])]).as_bytes()).unwrap();
    let xs = |d: &Drawing, code: i32| -> Vec<f64> {
        boundary(&write_dxf(d)).iter().filter(|(c, _)| *c == code).map(|(_, v)| v.parse().unwrap()).collect()
    };
    assert_eq!(xs(&d, 10), [0.0, -10.0, -10.0, 0.5, -1.5], "mirrored into the world plane");
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).map(|e| e.handle).unwrap();
    d.space_mut(&Space::Model).unwrap().modify(h, |e| e.kind.transform(&cadcraft_geom::Mat3::translate(cadcraft_geom::Vec2::new(100.0, 7.0))));
    assert_eq!(xs(&d, 10), [100.0, 90.0, 90.0, 100.5, 98.5]);
    assert_eq!(xs(&d, 21), [17.0, 7.0, 7.0, 14.0, 11.0]);
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn every_edge_of_an_open_path_survives_a_dwg_save() {
    cadcraft_io::dwg_worker::allow_in_process();
    let text = drawing(1, &[path(33, &open_edges(), &["1A0"])]);
    let mut d = read_dxf(text.as_bytes()).unwrap();
    for save in 0..2 {
        let dwg = cadcraft_io::write(&d, "open.dwg").unwrap();
        d = cadcraft_io::read(&dwg, "open.dwg").unwrap();
        assert_same(&boundary(&write_dxf(&d)), &boundary(&text), &format!("DWG save {save}"));
    }
}

/// A path nothing is left of isn't written, nor counted: a path of no edges is not a boundary.
#[test]
fn an_open_path_with_no_edges_is_left_out() {
    let mut d = read_dxf(drawing(1, &[path(33, &open_edges(), &[])]).as_bytes()).unwrap();
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).map(|e| e.handle).unwrap();
    let want = boundary(&write_dxf(&d));
    d.space_mut(&Space::Model).unwrap().modify(h, |e| {
        let EntityKind::Hatch(h) = &mut e.kind else { return };
        let path = |edges: Vec<Vec<cadcraft_geom::PolyVertex>>, polyline| cadcraft_doc::HatchOpenLoop {
            edges,
            polyline,
            boundary_flags: 33,
            sources: Vec::new(),
        };
        let point = cadcraft_geom::PolyVertex::new(cadcraft_geom::Vec2::new(3.0, 4.0));
        h.open_loops.insert(0, path(vec![vec![point]], None));
        h.open_loops.push(path(Vec::new(), None));
        h.open_loops.push(path(Vec::new(), Some(false)));
    });
    assert_same(&boundary(&write_dxf(&d)), &want, "only the path with edges");
}

/// `text` with its hatch in the plane of `n`.
fn in_plane(text: &str, n: (f64, f64, f64)) -> String {
    let plan = "210\n0\n220\n0\n230\n1\n";
    assert_eq!(text.matches(plan).count(), 1);
    text.replace(plan, &format!("210\n{}\n220\n{}\n230\n{}\n", n.0, n.1, n.2))
}

/// A polyline path of three vertices, 0,0 2,0 2,2, with a half circle on the side back to the first.
fn half_circle_last(flags: i64, closed: i64) -> String {
    format!("92\n{flags}\n72\n1\n73\n{closed}\n93\n3\n10\n0\n20\n0\n42\n0\n10\n2\n20\n0\n42\n0\n10\n2\n20\n2\n42\n1\n97\n0\n")
}

/// In a tilted plane arcs become chords. Whether a polyline path has a side back to its first
/// point is its own closed flag (73), not whether the path is flagged as not closed (92 bit 32).
#[test]
fn a_tilted_path_keeps_the_arc_of_its_last_side() {
    let n = (0.0, 0.6, 0.8);
    let d = read_dxf(in_plane(&drawing(1, &[half_circle_last(34, 1)]), n).as_bytes()).unwrap();
    let l = &hatch(&d).open_loops[0];
    assert_eq!(l.polyline, Some(true));
    assert!(l.edges[0].len() > 8, "the arc of the last side: {:?}", l.edges[0]);

    let d = read_dxf(in_plane(&drawing(1, &[half_circle_last(34, 0)]), n).as_bytes()).unwrap();
    let l = &hatch(&d).open_loops[0];
    assert_eq!((l.polyline, l.edges[0].len()), (Some(false), 3), "no last side: {:?}", l.edges[0]);

    let d = read_dxf(in_plane(&drawing(1, &[half_circle_last(2, 0)]), n).as_bytes()).unwrap();
    let l = &hatch(&d).loops[0];
    assert!(l.open);
    assert_eq!(l.vertices.len(), 3, "no last side: {:?}", l.vertices);
}

/// The arc a file gives for the missing side of an open path in a tilted plane is no side of it:
/// pattern lines end on the two sides it has, at the top and the left as seen from above.
#[test]
fn pattern_lines_do_not_end_on_the_missing_side_of_a_tilted_path() {
    let mut d = read_dxf(in_plane(&drawing(1, &[half_circle_last(2, 0)]), (0.0, 0.6, 0.8)).as_bytes()).unwrap();
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).map(|e| e.handle).unwrap();
    d.space_mut(&Space::Model).unwrap().modify(h, |e| {
        let EntityKind::Hatch(h) = &mut e.kind else { return };
        (h.pattern, h.solid, h.scale) = ("ANSI31".into(), false, 0.05);
    });
    let list = cadcraft_render::build(&d, &Space::Model, &cadcraft_render::Options::default());
    // The drawing's own line is at y = 10.
    let ends: Vec<_> = list.prims.iter().flat_map(|p| [list.points(p)[0], *list.points(p).last().unwrap()]).filter(|p| p.y < 5.0).collect();
    assert!(ends.len() > 4, "lines across the corner: {ends:?}");
    assert!(ends.iter().all(|p| p.y.abs() < 1e-6 || (p.x + 2.0).abs() < 1e-6), "{ends:?}");
}

/// Nor may a far open path decide it for another one, in a hatch that fills nothing.
#[test]
fn a_far_open_path_leaves_the_tilt_of_another_one() {
    let near = path(33, &[line((0.0, 0.0), (0.0, 1.0))], &[]);
    let far = path(33, &[line((1e9, 0.0), (1e9 + 1.0, 0.0))], &[]);
    let d = read_dxf(in_plane(&drawing(1, &[near, far]), (0.0, -0.6, 0.8)).as_bytes()).unwrap();
    let e = &hatch(&d).open_loops[0].edges[0];
    assert!(((e[1].p.y - e[0].p.y).abs() - 0.8).abs() < 1e-9, "seen from above: {e:?}");
}

/// A path that is only kept names all its objects or none; a cut list would pass for the whole one.
#[test]
fn an_open_path_keeps_every_object_it_names() {
    let d = read_dxf(drawing(1, &[path(33, &open_edges(), &["1A0"; 5000])]).as_bytes()).unwrap();
    assert_eq!(hatch(&d).open_loops[0].sources.len(), 5000);
}

/// Whether a small tilt shows is judged against the size of what is looked at: an open path far
/// away must not decide it for the filled one.
#[test]
fn a_far_open_path_leaves_the_tilt_of_the_filled_one() {
    let square = [((0.0, 0.0), (1.0, 0.0)), ((1.0, 0.0), (1.0, 1.0)), ((1.0, 1.0), (0.0, 1.0)), ((0.0, 1.0), (0.0, 0.0))];
    let square: Vec<String> = square.into_iter().map(|(a, b)| line(a, b)).collect();
    let far = path(33, &[line((1e9, 0.0), (1.1e9, 0.0))], &[]);
    let lowest = |paths: &[String]| {
        // 10 up in a plane tilted by a millionth: 1e-5 aside as seen from above.
        let text = in_plane(&drawing(1, paths), (0.0, 1e-6, 1.0)).replace("AcDbHatch\n10\n0\n20\n0\n30\n0\n", "AcDbHatch\n10\n0\n20\n0\n30\n10\n");
        let d = read_dxf(text.as_bytes()).unwrap();
        hatch(&d).loops[0].vertices.iter().map(|v| v.p.y).fold(f64::INFINITY, f64::min)
    };
    let alone = lowest(&[path(17, &square, &[])]);
    assert!((alone.abs() - 1e-5).abs() < 1e-8, "{alone}");
    assert_eq!(lowest(&[path(17, &square, &[]), far]), alone);
}

/// A curve is written as any number of lines, so a path that is only kept is read however many
/// edges it has. (Edges of an unknown kind keep this one small.)
#[test]
fn an_open_path_of_more_than_a_million_edges_is_read_whole() {
    let mut edges = vec!["72\n9\n".to_string(); 1_000_001];
    edges.push(line((3.0, 4.0), (5.0, 6.0)));
    let d = read_dxf(drawing(1, &[path(33, &edges, &["1A0"])]).as_bytes()).unwrap();
    let l = &hatch(&d).open_loops[0];
    assert_eq!((l.edges.len(), l.sources.as_slice()), (1, &[Handle(0x1A0)][..]));
}

/// Whether an object names the hatch among its reactors.
fn named(dxf: &str) -> bool {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    lines.windows(3).any(|w| w == ["{ACAD_REACTORS", "330", "1A1"])
}

/// The objects of a path that isn't written don't name the hatch either.
#[test]
fn an_object_of_a_path_left_out_has_no_reactor() {
    let mut d = read_dxf(drawing(1, &[path(33, &open_edges(), &["1A0"])]).as_bytes()).unwrap();
    assert!(named(&write_dxf(&d)), "a written path's object names the hatch");
    let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).map(|e| e.handle).unwrap();
    d.space_mut(&Space::Model).unwrap().modify(h, |e| {
        let EntityKind::Hatch(h) = &mut e.kind else { return };
        let mut empty = h.open_loops[0].clone();
        empty.edges = vec![vec![empty.edges[0][0]]];
        h.open_loops[0].sources.clear();
        h.open_loops.push(empty);
    });
    let text = write_dxf(&d);
    assert!(boundary(&text).contains(&(91, "1".to_string())));
    assert!(!named(&text));
}

/// The same for one path's edges, whose ends needn't meet.
#[test]
fn a_far_edge_leaves_the_tilt_of_the_others() {
    let edges = [line((0.0, 0.0), (0.0, 1.0)), line((1e9, 0.0), (1e9 + 1.0, 0.0))];
    let d = read_dxf(in_plane(&drawing(1, &[path(33, &edges, &[])]), (0.0, -0.6, 0.8)).as_bytes()).unwrap();
    let e = &hatch(&d).open_loops[0].edges[0];
    assert!(((e[1].p.y - e[0].p.y).abs() - 0.8).abs() < 1e-9, "seen from above: {e:?}");
}

/// Some of a path's objects alone aren't what it came from: with one gone, a save links it to none.
#[test]
fn a_path_with_an_object_missing_is_saved_without_links() {
    for (sources, links) in [(vec!["1A0"], 1), (vec!["1A0", "1AF"], 0)] {
        let d = read_dxf(drawing(1, &[path(33, &open_edges(), &sources)]).as_bytes()).unwrap();
        assert_eq!(hatch(&d).open_loops[0].sources.len(), sources.len());
        let text = write_dxf(&d);
        let of_path: Vec<_> = boundary(&text).into_iter().filter(|(c, _)| matches!(c, 97 | 330)).collect();
        assert_eq!(of_path.len(), 1 + links, "{of_path:?}");
        assert_eq!(of_path[0].1, links.to_string());
        assert_eq!(named(&text), links > 0, "the object left names the hatch only when linked");
    }
}
