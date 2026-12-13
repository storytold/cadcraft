//! Unit tests for ETRANSMIT option parsing, path handling, ZIP packaging, and reporting.

use serde_json::json;

use super::package::{build_zip, render_report};
use super::{
    BindMode, DepEntry, DepKind, DepStatus, MAX_NOTES_BYTES, PackageFormat, PackagedFile, PathMode, PlanSummary, TransmittalOptions, TransmittalPlan,
    parse_options, relative_archive_path, safe_relative_archive_path, stored_file_name,
};
use crate::cmd::file::SaveAs;

#[test]
fn parses_defaults_and_rejects_oversized_notes() {
    let opts = parse_options("etransmit", &json!({})).unwrap();
    assert_eq!(opts.format, PackageFormat::Zip);
    assert_eq!(opts.path_mode, PathMode::Organized);
    assert_eq!(opts.bind_xrefs, BindMode::None);
    assert!(!opts.purge);
    assert!(opts.include_fonts);
    assert!(opts.include_plot_styles);
    assert!(opts.include_data_links);
    assert!(!opts.overwrite);

    let big = "a".repeat(MAX_NOTES_BYTES + 1);
    assert!(parse_options("etransmit", &json!({ "notes": big })).is_err());
    assert!(parse_options("etransmit", &json!({ "format": "tar" })).is_err());
    assert!(parse_options("etransmit", &json!({ "pathMode": "abs" })).is_err());
    assert!(parse_options("etransmit", &json!({ "bindXrefs": "merge" })).is_err());
}

#[test]
fn computes_relative_archive_paths() {
    assert_eq!(relative_archive_path("main.dxf", "Xrefs/arch.dxf"), "Xrefs/arch.dxf");
    assert_eq!(relative_archive_path("Xrefs/arch.dxf", "Xrefs/grid.dxf"), "grid.dxf");
    assert_eq!(relative_archive_path("Xrefs/arch.dxf", "Images/logo.png"), "../Images/logo.png");
    assert_eq!(relative_archive_path("sub/a/host.dxf", "sub/b/img.png"), "../b/img.png");
}

#[test]
fn rejects_unsafe_relative_paths() {
    assert_eq!(safe_relative_archive_path(r"sub\arch.dxf").as_deref(), Some("sub/arch.dxf"));
    assert_eq!(safe_relative_archive_path("../outside.dxf"), None);
    assert_eq!(safe_relative_archive_path("/etc/passwd"), None);
    assert_eq!(safe_relative_archive_path(r"C:\drawings\host.dxf"), None);
    assert_eq!(safe_relative_archive_path(r"\\server\share\a.dxf"), None);
    assert_eq!(stored_file_name(r"C:\dir\plan.dxf"), "plan.dxf");
}

#[test]
fn zip_is_deterministic_and_blocks_traversal() {
    let entries = vec![
        PackagedFile { archive_path: "b.txt".into(), bytes: b"two".to_vec() },
        PackagedFile { archive_path: "a.txt".into(), bytes: b"one".to_vec() },
    ];
    let z1 = build_zip("etransmit", &entries).unwrap();
    let rev = vec![entries[1].clone(), entries[0].clone()];
    let z2 = build_zip("etransmit", &rev).unwrap();
    assert_eq!(z1, z2, "ZIP bytes must be independent of input order");

    let arch = craft_zip::Archive::open(&z1, craft_zip::Limits { max_entries: 100, max_total_bytes: 1 << 20 }).unwrap();
    let names: Vec<String> = arch.names().map(|e| e.into_owned()).collect();
    assert_eq!(names, vec!["a.txt", "b.txt"]);

    let bad_entry = vec![PackagedFile { archive_path: "../escape.txt".into(), bytes: b"x".to_vec() }];
    assert!(build_zip("etransmit", &bad_entry).is_err());
}

#[test]
fn report_renders_sorted_entries_and_warnings() {
    let opts = TransmittalOptions {
        format: PackageFormat::Zip,
        path_mode: PathMode::Organized,
        bind_xrefs: BindMode::None,
        purge: false,
        include_fonts: true,
        include_plot_styles: true,
        include_data_links: true,
        save_as: SaveAs::default(),
        overwrite: false,
        notes: Some("For review".into()),
    };
    let plan = TransmittalPlan {
        drawing_name: "main.dxf".into(),
        files: vec![
            DepEntry {
                kind: DepKind::Xref,
                stored_path: "missing.dxf".into(),
                resolved_path: None,
                archive_path: None,
                status: DepStatus::Missing,
                bytes: None,
                detail: Some("file not found".into()),
            },
            DepEntry {
                kind: DepKind::Drawing,
                stored_path: "main.dxf".into(),
                resolved_path: None,
                archive_path: Some("main.dxf".into()),
                status: DepStatus::Found,
                bytes: Some(42),
                detail: None,
            },
        ],
        summary: PlanSummary { total: 2, found: 1, missing: 1, refused: 0, total_bytes: 42 },
        notes: vec!["circular xref reference skipped".into()],
        entries: vec![],
    };
    let text = render_report(&plan, &opts);
    assert!(text.contains("Root drawing: main.dxf"));
    assert!(text.contains("For review"));
    let drawing_pos = text.find("[PACKAGED] (drawing) `main.dxf` -> `main.dxf` (42 B)").unwrap();
    let xref_pos = text.find("[MISSING] (xref) `missing.dxf` -> `-` (-) — file not found").unwrap();
    assert!(drawing_pos < xref_pos, "drawing row must appear before xref row");
    assert!(text.contains("circular xref reference skipped"));
}
