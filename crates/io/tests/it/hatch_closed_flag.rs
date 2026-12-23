//! A polyline hatch path keeps its stored closed flag (group 73) through a save. Other programs
//! don't fill a solid path stored as open, so writing every path as closed made shapes appear that
//! the original drawing didn't show.

use cadcraft_doc::{Common, Drawing, EntityKind, HatchLoop, Space};
use cadcraft_io::{read_dxf, write_dxf};

/// A solid hatch of one triangle per flag in `closed`.
fn triangles(closed: &[i64]) -> String {
    let paths: String = closed
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let x = 10 * i;
            format!("92\n3\n72\n0\n73\n{c}\n93\n3\n10\n{x}\n20\n0\n10\n{}\n20\n0\n10\n{x}\n20\n8\n97\n0\n", x + 1)
        })
        .collect();
    format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
         0\nHATCH\n5\n1A1\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n10\n0\n20\n0\n30\n0\n210\n0\n220\n0\n230\n1\n\
         2\nSOLID\n70\n1\n71\n0\n91\n{}\n{paths}75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n",
        closed.len()
    )
}

/// The closed flags (73) of the HATCH paths of a DXF.
fn flags(dxf: &str) -> Vec<String> {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let pairs = lines.as_chunks::<2>().0.iter();
    let paths = pairs.skip_while(|p| **p != ["0", "HATCH"]).skip_while(|p| p[0] != "91").take_while(|p| p[0] != "75");
    paths.filter(|p| p[0] == "73").map(|p| p[1].to_string()).collect()
}

#[test]
fn the_closed_flag_of_each_path_survives_a_dxf_save() {
    let d = read_dxf(triangles(&[0, 1, 0]).as_bytes()).unwrap();
    let saved = write_dxf(&d);
    assert_eq!(flags(&saved), ["0", "1", "0"]);
    assert_eq!(flags(&write_dxf(&read_dxf(saved.as_bytes()).unwrap())), ["0", "1", "0"]);
}

#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
#[test]
fn the_closed_flag_of_each_path_survives_a_dwg_save() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = read_dxf(triangles(&[0, 1, 0]).as_bytes()).unwrap();
    for _ in 0..2 {
        d = cadcraft_io::read(&cadcraft_io::write(&d, "t.dwg").unwrap(), "t.dwg").unwrap();
        assert_eq!(flags(&write_dxf(&d)), ["0", "1", "0"]);
    }
}

/// A path made in CADCraft, or saved in JSON before the flag was kept, is written closed.
#[test]
fn a_path_with_no_stored_flag_is_written_closed() {
    let read = read_dxf(triangles(&[1]).as_bytes()).unwrap();
    let Some(EntityKind::Hatch(mut h)) = read.model.iter().next().map(|e| e.kind.clone()) else { panic!("no hatch") };
    let vertices = serde_json::to_value(&h.loops[0].vertices).unwrap();
    h.loops = vec![serde_json::from_value::<HatchLoop>(serde_json::json!({ "vertices": vertices, "outer": true })).unwrap()];
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(h)).unwrap();
    assert_eq!(flags(&write_dxf(&d)), ["1"]);
}

/// The points of the HATCH paths of a DXF.
fn points(dxf: &str) -> Vec<(f64, f64)> {
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let pairs = lines.as_chunks::<2>().0.iter();
    let path: Vec<_> = pairs.skip_while(|p| **p != ["0", "HATCH"]).skip_while(|p| p[0] != "91").take_while(|p| p[0] != "75").collect();
    let values = |code: &'static str| path.iter().filter(move |p| p[0] == code).map(|p| p[1].parse::<f64>().unwrap());
    values("10").zip(values("20")).collect()
}

/// A path stored as open that comes back to its first point has its last side only by that repeated
/// point; one stored as closed has it anyway.
#[test]
fn an_open_path_keeps_the_repeated_point_of_its_last_side() {
    let triangle = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 0.0)];
    let vertices: String = triangle.iter().map(|(x, y)| format!("10\n{x}\n20\n{y}\n")).collect();
    for (closed, want) in [(0, &triangle[..]), (1, &triangle[..3])] {
        let text = triangles(&[closed]).replace("93\n3\n10\n0\n20\n0\n10\n1\n20\n0\n10\n0\n20\n8\n", &format!("93\n4\n{vertices}"));
        assert!(text.contains("93\n4\n"));
        let d = read_dxf(text.as_bytes()).unwrap();
        let once = write_dxf(&d);
        assert_eq!(points(&once), want, "73 = {closed}");
        assert_eq!(points(&write_dxf(&read_dxf(once.as_bytes()).unwrap())), want, "second save, 73 = {closed}");
        // It fills the same area either way.
        let area = d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.loops[0].vertices.clone()) } else { None });
        let outline = cadcraft_geom::Polyline { vertices: area.unwrap(), closed: true }.tessellate(1e-3);
        assert!((cadcraft_geom::shoelace(&outline).abs() - 50.0).abs() < 1e-9, "73 = {closed}");
    }
}
