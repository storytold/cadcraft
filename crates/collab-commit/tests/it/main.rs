//! TASK.md §8: the bytes a room commits open in a third-party application.
//!
//! Two clients edit one drawing through the room's command layer, each creating its own layer and
//! drawing on it. The room's authoritative drawing is built into the DXF commit plan and written
//! to a file; headless LibreOffice Draw imports that file and writes a PDF, and its PNG export of
//! the same import is read back to check that both clients' lines reached the page.
//!
//! The readers available on the build host (`agents`, 2026-12-12) are LibreOffice Draw and
//! poppler's renderer: LibreCAD, QCAD and ezdxf are not installed there, so the third-party
//! reader in this conformance is LibreOffice Draw. An empty drawing is not a usable control:
//! LibreOffice refuses to load a DXF with no entities ("source file could not be loaded"), so the
//! guard against a blank page is the ink on the rendered PNG — two horizontal bands of different
//! widths, one per client's layer.
//!
//! The test is env-gated by `CRAFT_SOFFICE=1`: without the variable it returns before writing
//! anything, so `cargo xtask ci` on a host without LibreOffice stays green. The commands and the
//! measurement are recorded in `docs/collab/STATUS.md` §5.29.

mod publication;
mod unsupported;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use cadcraft_collab::{Change, TableRegistry, TableRenames, apply, diff_all};
use cadcraft_collab_client::Role;
use cadcraft_collab_commit::{CommitFormat, may_publish, plan};
use cadcraft_collab_server::{Peer, Room};
use cadcraft_doc::geom::Vec3;
use cadcraft_doc::{Common, Drawing, EntityKind, Line, Space};
use cadcraft_engine::{DocState, Session};

fn count(drawing: &Drawing) -> usize {
    drawing.space(&Space::Model).map_or(0, |space| space.len())
}

fn line(a: [f64; 2], b: [f64; 2]) -> EntityKind {
    EntityKind::Line(Line { a: Vec3::new(a[0], a[1], 0.0), b: Vec3::new(b[0], b[1], 0.0) })
}

/// The room's command layer for this conformance: the payload is the change set it journals.
fn executor(drawing: &mut Drawing, payload: &str) -> Result<Vec<Change>, String> {
    let changes: Vec<Change> = serde_json::from_str(payload).map_err(|error| error.to_string())?;
    apply(drawing, &changes).map_err(|error| error.to_string())?;
    Ok(changes)
}

/// A client's change set: it draws `kind` on `layer`, creating the layer if the drawing lacks it.
fn change_set(drawing: &Drawing, layer: &str, kind: EntityKind) -> Vec<Change> {
    let mut after = drawing.clone();
    after.add(&Space::Model, Common { layer: layer.into(), ..Default::default() }, kind).expect("the entity is on a space the drawing has");
    let mut registry = TableRegistry::new();
    registry.reconcile(drawing);
    diff_all(drawing, &after, &mut registry, &TableRenames::default()).expect("a diff of two drawings the room built")
}

fn submit(room: &mut Room, peer: &Peer, id: &str, changes: &[Change]) {
    let payload = serde_json::to_string(changes).expect("a change set is JSON");
    room.submit(peer, id, &payload).expect("an editor's change set applies");
}

#[test]
fn a_room_commit_opens_in_a_third_party_reader() {
    if std::env::var("CRAFT_SOFFICE").as_deref() != Ok("1") {
        eprintln!("skipping: set CRAFT_SOFFICE=1 on a host with LibreOffice Draw");
        return;
    }

    // Two clients: each draws on its own layer, and the second change set names a layer the first
    // one created, so the layer table travels with the geometry the commit publishes. The lines
    // differ in length, so the rendering can tell the two layers apart.
    let mut room = Room::new(Drawing::new_metric(), executor);
    let ann = Peer::new("ann", "w1", Role::Editor);
    let bob = Peer::new("bob", "w2", Role::Editor);
    room.join(ann.clone());
    room.join(bob.clone());

    let ann_changes = change_set(room.drawing(), "WALLS", line([0.0, 0.0], [10.0, 0.0]));
    submit(&mut room, &ann, "ann-1", &ann_changes);
    let bob_changes = change_set(room.drawing(), "DOORS", line([2.0, 5.0], [6.0, 5.0]));
    submit(&mut room, &bob, "bob-1", &bob_changes);
    assert_eq!(room.version(), 2, "one version per change set");
    assert_eq!(count(room.drawing()), 2, "both clients' geometry is in the room");
    let layers: Vec<&str> = room.drawing().layers.iter().map(|layer| layer.name.as_str()).collect();
    for name in ["WALLS", "DOORS"] {
        assert!(layers.iter().any(|layer| layer.eq_ignore_ascii_case(name)), "the layer `{name}` is in the room: {layers:?}");
    }

    // The commit the cabinet would receive, built from the room's snapshot drawing.
    let snapshot = room.snapshot();
    let mut session = Session::empty();
    session.docs.push(DocState::new(snapshot.drawing.clone(), "Drawing1", None));
    session.active = 0;

    let plan = plan(&session, snapshot.version, CommitFormat::Dxf).expect("the room's drawing writes as DXF");
    assert_eq!(plan.version, snapshot.version);
    assert!(plan.not_saved.is_empty(), "lines and layers are kept by DXF: {:?}", plan.not_saved);
    assert!(may_publish(&plan), "a file that keeps everything is publishable");

    // The commit is a file CADCraft reopens, not a second serialization: geometry and layers are
    // the room's, so the external reader sees the same drawing.
    let reopened = cadcraft_io::read(&plan.bytes, "commit.dxf").expect("the committed DXF reopens");
    assert_eq!(count(&reopened), 2, "both clients' geometry is in the committed file");
    assert_eq!(reopened.space(&Space::Model), snapshot.drawing.space(&Space::Model), "the committed geometry is the room's");
    for name in ["WALLS", "DOORS"] {
        assert!(reopened.layer(name).is_some(), "the layer `{name}` is in the committed file");
    }

    let dir = std::env::var_os("CRAFT_SOFFICE_OUT")
        .map_or_else(|| std::env::temp_dir().join(format!("cadcraft-commit-{}", std::process::id())), PathBuf::from);
    fs::create_dir_all(&dir).expect("a scratch directory");
    let dxf = dir.join("commit.dxf");
    fs::write(&dxf, &plan.bytes).expect("the plan is written to a file");

    // The operator's check: LibreOffice Draw imports the commit and writes a PDF.
    let pdf = soffice(&dxf, &dir, "pdf");
    let pdf_bytes = fs::read(&pdf).expect("LibreOffice wrote a PDF");
    assert!(pdf_bytes.starts_with(b"%PDF-"), "the converted file is a PDF");
    assert!(pdf_bytes.len() > 1024, "the PDF is a page, not an empty file: {} bytes", pdf_bytes.len());

    // The content check: the same import rendered as a PNG carries both clients' lines. The
    // 10-unit WALLS line and the 4-unit DOORS line share one scale, so their bands differ in
    // width; a page that imported nothing has no bands at all.
    let png = soffice(&dxf, &dir, "png");
    let page = image::load_from_memory(&fs::read(&png).expect("LibreOffice wrote a PNG")).expect("the PNG decodes").to_luma8();
    let bands = ink_bands(&page);
    assert!(bands.len() >= 2, "both clients' lines reached the page: {bands:?}");
    let widest = bands.iter().map(|band| band.2).max().unwrap_or(0);
    let narrowest = bands.iter().map(|band| band.2).min().unwrap_or(0);
    assert!(widest * 2 > narrowest * 3, "the 10-unit line is wider than the 4-unit one on the page: {bands:?}");

    println!(
        "commit opens: {} bytes DXF at version {} -> {} bytes PDF, {} {} ({})",
        plan.bytes.len(),
        plan.version,
        pdf_bytes.len(),
        bands.len(),
        if bands.len() == 1 { "band" } else { "bands" },
        pdf.display()
    );
}

/// Ink bands of a rendered page: `(first row, last row, width in columns)` for each run of rows
/// that carry dark pixels. A one-row gap is inside a band, as an anti-aliased line may dip.
fn ink_bands(page: &image::GrayImage) -> Vec<(u32, u32, u32)> {
    let mut rows = Vec::with_capacity(page.height() as usize);
    for y in 0..page.height() {
        let mut min = u32::MAX;
        let mut max = 0;
        let mut inked = false;
        for x in 0..page.width() {
            if page.get_pixel(x, y).0[0] < 180 {
                inked = true;
                min = min.min(x);
                max = max.max(x);
            }
        }
        rows.push(inked.then_some((min, max)));
    }

    let mut bands: Vec<(u32, u32, u32)> = Vec::new();
    let mut open: Option<(u32, u32, u32)> = None;
    let mut gap = 0;
    for (y, row) in rows.iter().enumerate() {
        let y = u32::try_from(y).unwrap_or(u32::MAX);
        match row {
            Some((min, max)) => {
                gap = 0;
                open = Some(match open {
                    None => (y, y, max - min),
                    Some((first, _, width)) => (first, y, width.max(max - min)),
                });
            }
            None if open.is_some() && gap < 1 => gap += 1,
            None => {
                if let Some(band) = open.take() {
                    bands.push(band);
                }
            }
        }
    }
    if let Some(band) = open {
        bands.push(band);
    }
    bands
}

/// Import `dxf` with headless LibreOffice Draw and convert it to `format` (`pdf` or `png`).
///
/// A private user profile keeps the import in this process: a LibreOffice instance another build
/// started must not answer instead, and two concurrent runs must not share a profile.
fn soffice(dxf: &Path, out: &Path, format: &str) -> PathBuf {
    let profile = out.join(format!("profile-{format}"));
    fs::create_dir_all(&profile).expect("a private LibreOffice profile");
    let output = Command::new("soffice")
        .arg(format!("-env:UserInstallation=file://{}", profile.display()))
        .args(["--headless", "--nologo", "--nodefault", "--norestore", "--infilter=draw_import", "--convert-to", format, "--outdir"])
        .arg(out)
        .arg(dxf)
        .output()
        .expect("soffice is installed: gate the test with CRAFT_SOFFICE=1 only on such a host");
    assert!(
        output.status.success(),
        "LibreOffice imported the commit: stdout {:?}, stderr {:?}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let stem = dxf.file_stem().map_or_else(|| "out".into(), |stem| stem.to_string_lossy().into_owned());
    let converted = out.join(format!("{stem}.{format}"));
    assert!(
        converted.is_file(),
        "LibreOffice wrote {stem}.{format}: stdout {:?}, stderr {:?}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    converted
}
