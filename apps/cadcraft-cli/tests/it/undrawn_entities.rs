//! Image exports report how many model-space entities they can't draw, by type. The exit code
//! stays 0 (#1208).

use std::process::{Command, Output};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cadcraft-cli")).args(args).output().unwrap()
}

/// A fresh scratch directory that is removed on drop, also when an assertion fails.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cc-cli-{tag}-{}", std::process::id()));
        // A directory left behind by an earlier run with the same process id must not leak in.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).expect("create scratch dir");
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A line, two foreign REGIONs and a PDF underlay: the last three are kept as unknown entities.
const PROXIES: &str = "0\nSECTION\n2\nENTITIES\n\
0\nLINE\n8\n0\n10\n0\n20\n0\n11\n5\n21\n5\n\
0\nREGION\n8\n0\n70\n1\n1\nabc\n\
0\nREGION\n8\n0\n70\n1\n1\ndef\n\
0\nPDFUNDERLAY\n8\n0\n10\n0\n20\n0\n41\n1\n42\n1\n43\n1\n\
0\nENDSEC\n0\nEOF\n";

#[test]
fn convert_to_an_image_warns_about_entities_it_cannot_draw() {
    let scratch = Scratch::new("undrawn");
    let dir = scratch.0.clone();
    let input = dir.join("proxies.dxf");
    std::fs::write(&input, PROXIES).unwrap();
    let input = input.to_str().unwrap();

    let out = cli(&["info", input]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    // The unmodelled ones count under their own DXF names, not all together as `Proxy`.
    assert_eq!(v["counts"]["REGION"], 2, "{v}");
    assert_eq!(v["counts"]["PDFUNDERLAY"], 1, "{v}");

    for ext in ["svg", "png", "pdf"] {
        let image = dir.join(format!("out.{ext}"));
        let out = cli(&["convert", input, image.to_str().unwrap()]);
        assert!(out.status.success(), "{:?}: {}", out.status, String::from_utf8_lossy(&out.stderr));
        let err = String::from_utf8_lossy(&out.stderr);
        let warnings: Vec<&str> = err.lines().filter(|l| l.contains("not drawn")).collect();
        assert_eq!(warnings.len(), 1, "{ext}: {err}");
        assert_eq!(warnings[0], format!("{input}: 3 entities not drawn (PDFUNDERLAY: 1, REGION: 2)"), "{ext}");
    }

    // A DXF copy keeps them, so there is nothing to warn about.
    let copy = dir.join("copy.dxf");
    let out = cli(&["convert", input, copy.to_str().unwrap()]);
    assert!(out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("not drawn"), "{}", String::from_utf8_lossy(&out.stderr));

    // A drawing without them: no warning.
    let sample = dir.join("sample.dxf");
    assert!(cli(&["sample", "floorplan", sample.to_str().unwrap()]).status.success());
    let out = cli(&["convert", sample.to_str().unwrap(), dir.join("sample.svg").to_str().unwrap()]);
    assert!(out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("not drawn"), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn run_image_export_warns_about_undrawn_entities() {
    let scratch = Scratch::new("run-undrawn");
    let input = scratch.0.join("proxies.dxf");
    std::fs::write(&input, PROXIES).unwrap();
    let image = scratch.0.join("out.svg");
    let out = cli(&["run", input.to_str().unwrap(), "--export", image.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {err}", out.status);
    assert!(image.is_file());
    assert!(out.stdout.is_empty(), "the warning belongs on stderr");
    let warnings: Vec<&str> = err.lines().filter(|l| l.contains("not drawn")).collect();
    assert_eq!(warnings, [format!("{}: 3 entities not drawn (PDFUNDERLAY: 1, REGION: 2)", image.display())], "{err}");

    let copy = scratch.0.join("copy.dxf");
    let out = cli(&["run", input.to_str().unwrap(), "--export", copy.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {err}", out.status);
    assert!(copy.is_file());
    assert!(!err.contains("not drawn"), "{err}");
}

/// An original, synthetic DXF. Only the nested block holds a solid, so the model-space
/// proxy check sees an ordinary INSERT. The solid's payload is deliberately opaque.
fn nested_solid(model: &str) -> String {
    format!(
        "0\nSECTION\n2\nBLOCKS\n\
         0\nBLOCK\n2\nCore\n70\n0\n10\n0\n20\n0\n30\n0\n\
         0\n3DSOLID\n8\n0\n70\n1\n1\nstub\n0\nENDBLK\n\
         0\nBLOCK\n2\nGroup\n70\n0\n10\n0\n20\n0\n30\n0\n\
         0\nINSERT\n2\nCore\n10\n0\n20\n0\n0\nENDBLK\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n{model}0\nENDSEC\n0\nEOF\n"
    )
}

const INSERT: &str = "0\nINSERT\n2\nGroup\n10\n0\n20\n0\n";

#[test]
fn svg_warns_when_a_populated_model_produces_no_geometry() {
    let scratch = Scratch::new("empty-svg");
    let input = scratch.0.join("nested.dxf");
    std::fs::write(&input, nested_solid(INSERT)).unwrap();
    let input = input.to_str().unwrap();
    let image = scratch.0.join("preview.svg");
    let image = image.to_str().unwrap();
    let convert = ["convert", input, image];
    let export = ["run", input, "--export", image, "--background", "transparent"];
    for args in [convert.as_slice(), export.as_slice()] {
        let out = cli(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && out.stdout.is_empty(), "{err}");
        let svg = std::fs::read_to_string(image).unwrap();
        assert_eq!(svg.contains("<rect"), args[0] == "convert", "{svg}");
        let notes: Vec<_> = err.lines().filter(|l| l.contains("no drawing geometry")).collect();
        assert_eq!(notes.len(), 1, "{err}");
        assert!(notes[0].starts_with(image), "{err}");
    }
}

#[test]
fn svg_does_not_warn_for_an_empty_model_or_a_drawable_one() {
    let scratch = Scratch::new("svg-controls");
    let input = scratch.0.join("model.dxf");
    let output = scratch.0.join("preview.svg");
    let line = "0\nLINE\n10\n0\n20\n0\n11\n3\n21\n4\n";
    let mixed = format!("{INSERT}{line}");
    for (model, window) in [("", false), (mixed.as_str(), false), (line, true)] {
        std::fs::write(&input, nested_solid(model)).unwrap();
        let mut args = vec!["convert", input.to_str().unwrap(), output.to_str().unwrap()];
        if window {
            args.extend(["--window", "50,50,60,60"]);
        }
        let out = cli(&args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{err}");
        assert!(!err.contains("no drawing geometry"), "{err}");
    }
}

/// A frameless wipeout's white mask alone leaves the page looking blank, so it earns the
/// empty-SVG warning; the default visible frame is drawing geometry (review on #4555).
#[test]
fn svg_warns_when_only_frameless_wipeout_masks_paint_the_page() {
    let scratch = Scratch::new("wipeout-svg");
    let points = r#"wipeout {"points": [[0,0],[4,0],[4,3],[0,3]]}"#;
    let masks = scratch.0.join("masks.dxf");
    let out = cli(&["run", "--cmd", points, "--cmd", r#"wipeout {"frames": "off"}"#, "--save", masks.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let image = scratch.0.join("preview.svg");
    let out = cli(&["convert", masks.to_str().unwrap(), image.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let notes: Vec<_> = err.lines().filter(|l| l.contains("no drawing geometry")).collect();
    assert_eq!(notes.len(), 1, "{err}");
    assert!(notes[0].starts_with(image.to_str().unwrap()), "{err}");

    // The default frame is visible geometry: no warning.
    let framed = scratch.0.join("framed.dxf");
    let out = cli(&["run", "--cmd", points, "--save", framed.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = cli(&["convert", framed.to_str().unwrap(), image.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(!err.contains("no drawing geometry"), "{err}");
}

/// An OLE2FRAME's frame outline is drawn, so an image export doesn't call it an undrawn entity (#2422); it
/// says once that the OLE content inside the frame is not drawn (review on #2587).
#[test]
fn an_ole_frame_is_noted_as_frame_only() {
    let scratch = Scratch::new("ole");
    let dir = scratch.0.clone();
    let input = dir.join("ole.dxf");
    let ole = "0\nSECTION\n2\nENTITIES\n0\nOLE2FRAME\n8\n0\n100\nAcDbOle2Frame\n10\n0\n20\n0\n30\n0\n11\n5\n21\n-3\n31\n0\n0\nENDSEC\n0\nEOF\n";
    std::fs::write(&input, ole).unwrap();
    let out = cli(&["convert", input.to_str().unwrap(), dir.join("out.png").to_str().unwrap()]);
    assert!(out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("entity not drawn") && !err.contains("entities not drawn"), "{err}");
    let notes: Vec<&str> = err.lines().filter(|l| l.contains("OLE")).collect();
    assert_eq!(notes, [format!("{}: 1 OLE object shown as the frame only (the OLE content is not drawn)", input.display())], "{err}");
}

/// An OLE2FRAME without usable corners (here group 11/21 missing) has no outline to draw, so it is
/// an undrawn entity, not "shown as the frame only" (review on #2587).
#[test]
fn an_ole_frame_without_corners_is_counted_as_not_drawn() {
    let scratch = Scratch::new("ole-nocorner");
    let dir = scratch.0.clone();
    let input = dir.join("ole.dxf");
    let ole = "0\nSECTION\n2\nENTITIES\n0\nOLE2FRAME\n8\n0\n100\nAcDbOle2Frame\n10\n0\n20\n0\n30\n0\n0\nENDSEC\n0\nEOF\n";
    std::fs::write(&input, ole).unwrap();
    let out = cli(&["convert", input.to_str().unwrap(), dir.join("out.png").to_str().unwrap()]);
    assert!(out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(&format!("{}: 1 entity not drawn (OLE2FRAME: 1)", input.display())), "{err}");
    assert!(!err.contains("frame only"), "{err}");
}
