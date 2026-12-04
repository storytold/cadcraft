//! A DCL form for unit tests of the windows that wait behind one.

use crate::CadApp;

/// The folder that holds the form's DCL file, removed on drop.
pub(crate) struct Form(std::path::PathBuf);

impl Drop for Form {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Open a form with OK and Cancel on the active drawing, as a routine does.
pub(crate) fn open(app: &mut CadApp) -> Form {
    open_after(app, "")
}

/// [`open`], from a routine that first evaluates `before`.
pub(crate) fn open_after(app: &mut CadApp, before: &str) -> Form {
    static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let made = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let dir = std::env::temp_dir().join(format!(
        "cadcraft-test-form-{}-{made}-{}",
        std::process::id(),
        MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    // `create_dir` fails on a folder that is already there, so only one made here is removed.
    std::fs::create_dir(&dir).unwrap();
    let form = Form(dir);
    let path = form.0.join("probe.dcl");
    std::fs::write(&path, "probe : dialog {\n  label = \"Probe\";\n  ok_cancel;\n}\n").unwrap();
    let quoted = path.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
    assert!(app.cmdline(&format!("(progn {before} (setq id (load_dialog \"{quoted}\")) (new_dialog \"probe\" id) (start_dialog))")).is_none());
    assert!(app.session.dialog_active(), "{:?}", app.session.log);
    form
}
