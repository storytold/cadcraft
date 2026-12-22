//! Image exports hint which paper-space layouts hold geometry when model space is empty. The
//! exit code stays 0.

use std::process::{Command, Output};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cadcraft-cli")).args(args).output().unwrap()
}

/// A fresh scratch directory that is removed on drop, also when an assertion fails.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cc-cli-{tag}-{}", std::process::id()));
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

fn write_paper_space_only_dxf(path: &std::path::Path) {
    let out =
        cli(&["run", "--cmd", r#"layout.set {"name":"Layout1"}"#, "--cmd", r#"line {"points":[[0,0],[10,0]]}"#, "--save", path.to_str().unwrap()]);
    assert!(out.status.success(), "{:?}: {}", out.status, String::from_utf8_lossy(&out.stderr));
}

#[test]
fn convert_to_an_image_hints_populated_paper_space_layouts_when_model_is_empty() {
    let scratch = Scratch::new("empty-model-convert");
    let dir = scratch.0.clone();
    let input = dir.join("paper.dxf");
    write_paper_space_only_dxf(&input);
    let input = input.to_str().unwrap();

    for ext in ["svg", "png", "pdf"] {
        let image = dir.join(format!("out.{ext}"));
        let out = cli(&["convert", input, image.to_str().unwrap()]);
        assert!(out.status.success(), "{:?}: {}", out.status, String::from_utf8_lossy(&out.stderr));
        assert!(out.stdout.is_empty(), "{ext}: expected hint on stderr, got stdout: {}", String::from_utf8_lossy(&out.stdout));
        let err = String::from_utf8_lossy(&out.stderr);
        let hints: Vec<&str> = err.lines().filter(|l| l.contains("model space is empty")).collect();
        assert_eq!(hints.len(), 1, "{ext}: {err}");
        assert_eq!(
            hints[0],
            format!(
                "{input}: model space is empty; geometry exists on paper-space layout(s): Layout1 (1 entity) (plot a layout with `cadcraft-cli run` and `plot`)"
            ),
            "{ext}"
        );
    }

    // A DXF copy keeps the layouts, so there is no image hint.
    let copy = dir.join("copy.dxf");
    let out = cli(&["convert", input, copy.to_str().unwrap()]);
    assert!(out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("model space is empty"), "{}", String::from_utf8_lossy(&out.stderr));

    // A drawing with model-space geometry emits no empty-model hint.
    let sample = dir.join("sample.dxf");
    assert!(cli(&["sample", "floorplan", sample.to_str().unwrap()]).status.success());
    let out = cli(&["convert", sample.to_str().unwrap(), dir.join("sample.svg").to_str().unwrap()]);
    assert!(out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("model space is empty"), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn run_image_export_hints_populated_paper_space_layouts_when_model_is_empty() {
    let scratch = Scratch::new("empty-model-run");
    let input = scratch.0.join("paper.dxf");
    write_paper_space_only_dxf(&input);
    let image = scratch.0.join("out.svg");
    let out = cli(&["run", input.to_str().unwrap(), "--export", image.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {err}", out.status);
    assert!(image.is_file());
    assert!(out.stdout.is_empty(), "the hint belongs on stderr");
    let hints: Vec<&str> = err.lines().filter(|l| l.contains("model space is empty")).collect();
    assert_eq!(
        hints,
        [format!(
            "{}: model space is empty; geometry exists on paper-space layout(s): Layout1 (1 entity) (plot a layout with `cadcraft-cli run` and `plot`)",
            image.display()
        )],
        "{err}"
    );

    let copy = scratch.0.join("copy.dxf");
    let out = cli(&["run", input.to_str().unwrap(), "--export", copy.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {err}", out.status);
    assert!(copy.is_file());
    assert!(!err.contains("model space is empty"), "{err}");
}
