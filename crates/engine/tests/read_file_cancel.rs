//! A background open can be cancelled (#3830): `read_file_with` stops at its checks with an error
//! ending in `OPEN_CANCELLED`, hands its `ReadControl` to the installed controlled reader, and a
//! read cancelled while the reader runs is reported as cancelled, not as a drawing. `read_file`
//! keeps the plain `IoHooks::read`.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::Mutex;

use cadcraft_doc::read_control::{ReadControl, ReadStage};
use cadcraft_doc::{Block, Drawing};
use cadcraft_engine::cmd::file::{IoHooks, OPEN_CANCELLED, read_file, read_file_with, set_controlled_read, set_io};

/// The names the plain reader ([`IoHooks::read`]) was given. Tests run in parallel, so each
/// looks only for its own file names.
static PLAIN_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The names the controlled reader was given.
static CONTROLLED_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn read_by(reader: &Mutex<Vec<String>>, name: &str) -> usize {
    reader.lock().unwrap().iter().filter(|s| s.contains(name)).count()
}

/// The controlled reader: reports a stage, and for a file named `cancel-inside` cancels its own
/// control, as a person pressing Cancel while the reader runs would.
fn controlled(_bytes: &[u8], name: &str, control: &ReadControl) -> Result<Drawing, String> {
    CONTROLLED_NAMES.lock().unwrap().push(name.to_string());
    control.report(ReadStage::ReadingRecords, 1, 2);
    if name.contains("cancel-inside") {
        control.cancel();
    }
    let mut d = Drawing::new_metric();
    if name.contains("two-xrefs") {
        for file in ["one-cancel-inside.dxf", "two-cancel-inside.dxf"] {
            let mut b = Block::new(file);
            b.xref_path = Some(file.into());
            d.blocks.insert(file.into(), std::sync::Arc::new(b));
        }
    }
    Ok(d)
}

fn install() {
    set_io(IoHooks {
        read: |_, name| {
            PLAIN_NAMES.lock().unwrap().push(name.to_string());
            if name.contains("undecodable") {
                return Err("no sections found".into());
            }
            Ok(Drawing::new_metric())
        },
        write: |_, _| Ok(Vec::new()),
        plot: None,
    });
    set_controlled_read(controlled);
}

struct Dir(std::path::PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("cadcraft-read-cancel-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn file(&self, name: &str) -> std::path::PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, b"0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n").unwrap();
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_read_cancelled_before_it_starts_runs_no_reader() {
    install();
    let dir = Dir::new("before");
    let p = dir.file("cancelled-first.dxf");
    let control = ReadControl::new();
    control.cancel();
    let e = read_file_with(&p, &control).err().expect("a cancelled read is an error");
    assert!(e.ends_with(OPEN_CANCELLED) && e.contains("cancelled-first.dxf"), "{e}");
    let read = || (read_by(&CONTROLLED_NAMES, "cancelled-first"), read_by(&PLAIN_NAMES, "cancelled-first"));
    assert_eq!(read(), (0, 0), "no reader ran for the cancelled read");
    assert_eq!(control.progress(), (ReadStage::Starting, None), "not even the file was read");
    // The same file, not cancelled, goes to the controlled reader and not the plain one.
    assert!(read_file_with(&p, &ReadControl::new()).is_ok());
    assert_eq!(read(), (1, 0), "with a control, the controlled reader reads it");
}

#[test]
fn the_controlled_reader_gets_the_control_and_the_read_ends_finishing() {
    install();
    let dir = Dir::new("stages");
    let p = dir.file("plan.dxf");
    let control = ReadControl::new();
    let f = read_file_with(&p, &control);
    assert!(f.is_ok(), "{:?}", f.err());
    assert_eq!(control.progress(), (ReadStage::Finishing, None), "file, records, then finishing");
    // Finishing is set whichever reader ran: the controlled one is the reader that read it.
    assert_eq!((read_by(&CONTROLLED_NAMES, "plan.dxf"), read_by(&PLAIN_NAMES, "plan.dxf")), (1, 0));
}

#[test]
fn a_read_cancelled_while_the_reader_runs_is_reported_as_cancelled() {
    install();
    let dir = Dir::new("inside");
    let p = dir.file("cancel-inside.dxf");
    let control = ReadControl::new();
    let e = read_file_with(&p, &control).err().expect("the drawing read after the cancel is dropped");
    assert_eq!(control.progress().0, ReadStage::ReadingRecords, "it goes no further");
    assert!(e.ends_with(OPEN_CANCELLED) && e.contains("cancel-inside.dxf"), "named like any failed open: {e}");
}

/// Cancelled while the first of its xrefs is read: the other is not, and nothing opens (#1625).
#[test]
fn a_read_cancelled_among_the_xrefs_reads_no_more_of_them() {
    install();
    let dir = Dir::new("xrefs");
    let p = dir.file("two-xrefs.dxf");
    dir.file("one-cancel-inside.dxf");
    dir.file("two-cancel-inside.dxf");
    let control = ReadControl::new();
    let e = read_file_with(&p, &control).err().expect("a cancelled read is an error");
    assert!(e.ends_with(OPEN_CANCELLED) && e.contains("two-xrefs.dxf"), "{e}");
    assert_eq!(control.progress(), (ReadStage::LoadingXrefs, None));
    let read = read_by(&CONTROLLED_NAMES, "one-cancel-inside") + read_by(&CONTROLLED_NAMES, "two-cancel-inside");
    assert_eq!(read, 1, "the xref being read when the cancel came");
}

#[test]
fn a_decode_error_names_the_file() {
    install();
    let dir = Dir::new("decode");
    let e = read_file(&dir.file("undecodable.dxf")).err().expect("the reader refuses it");
    assert!(e.contains("undecodable.dxf") && e.contains("no sections found"), "names the file and the reason: {e}");
    assert_eq!(e.matches("undecodable.dxf").count(), 1, "named once: {e}");
}

#[test]
fn a_decode_error_of_opened_contents_names_the_file() {
    install();
    let mut s = cadcraft_engine::Session::new();
    let data = cadcraft_engine::cmd::file::base64_encode(b"not a drawing");
    let e = s.execute("open", &serde_json::json!({ "data": data, "name": "undecodable-upload.dxf" })).expect_err("the reader refuses it");
    let e = e.to_string();
    assert!(e.contains("undecodable-upload.dxf") && e.contains("no sections found"), "names the file and the reason: {e}");
    assert_eq!(e.matches("undecodable-upload.dxf").count(), 1, "named once: {e}");
}

#[test]
fn read_file_without_a_control_still_opens_and_reports_errors_as_before() {
    install();
    let dir = Dir::new("plain");
    assert!(read_file(&dir.file("plain-only.dxf")).is_ok());
    assert_eq!((read_by(&PLAIN_NAMES, "plain-only"), read_by(&CONTROLLED_NAMES, "plain-only")), (1, 0), "read_file keeps IoHooks::read");
    let missing = dir.0.join("missing.dxf");
    let e = read_file(&missing).err().expect("a missing file is an error");
    assert!(!e.ends_with(OPEN_CANCELLED), "a failure is not a cancel: {e}");
}
