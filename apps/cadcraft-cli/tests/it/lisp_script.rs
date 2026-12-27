//! AutoLISP drawing changes made by `run`.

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

/// The loop takes many slices: the circle drawn after it is in the saved drawing, and the next
/// line runs once the routine has ended.
#[test]
fn a_long_routine_in_a_script_draws_before_the_save() {
    let scratch = Scratch::new("lisp-script");
    let saved = scratch.0.join("out.dxf");
    let saved = saved.to_str().unwrap();
    let script = r#"(progn (repeat 1000000 (setq x 1)) (command "circle" "0,0" "5") (princ "done"))\n(princ (+ x 1))"#;
    let out = cli(&["run", "--metric", "--script", script, "--save", saved]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {err}", out.status);
    assert!(err.lines().any(|l| l == "done") && err.lines().any(|l| l == "2"), "{err}");
    let info = cli(&["info", saved]);
    let v: serde_json::Value = serde_json::from_slice(&info.stdout).unwrap();
    assert_eq!(v["counts"]["Circle"], 1, "{v}");
}

/// Read the changed entity again instead of trusting the list returned by entmod.
#[test]
fn entmod_applies_appended_common_groups() {
    let script = r#"(progn
        (command "_.line" '(0 0) '(10 5) "")
        (setq e (entlast) ed (entget e))
        (entmod (append ed '((62 . 1) (6 . "DASHED") (370 . 35))))
        (setq ed (entget e))
        (entmod (append ed '((420 . 1193046) (440 . 16777216))))
        (setq after (entget e))
        (princ (list (cdr (assoc 62 ed)) (cdr (assoc 6 after)) (cdr (assoc 370 after))
                     (cdr (assoc 420 after)) (cdr (assoc 440 after)) (cdr (assoc 11 after)))))"#;
    let out = cli(&["run", "--metric", "--cmd", r#"linetype {"load":"*"}"#, "--script", &script.replace('\n', " ")]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {err}", out.status);
    assert!(err.lines().any(|line| line == "(1 DASHED 35 1193046 16777216 (10.0 5.0 0.0))"), "{err}");
}

/// Appending a common group the entity already has replaces the earlier value.
#[test]
fn entmod_replaces_existing_common_groups_with_appended_groups() {
    let script = r#"(progn
        (command "_.line" '(0 0) '(10 5) "")
        (setq e (entlast) ed (entget e))
        (entmod (append ed '((62 . 1) (6 . "DASHED") (370 . 35) (440 . 16777216))))
        (setq ed (entget e))
        (entmod (append ed '((62 . 3) (6 . "CENTER") (370 . 50) (440 . 33554559))))
        (setq col (cdr (assoc 62 (entget e))) ed (entget e))
        (entmod (append ed '((420 . 1193046))))
        (setq ed (entget e))
        (entmod (append ed '((420 . 255))))
        (setq after (entget e))
        (entmod (append after '((62 . 256) (6 . "ByLayer") (370 . -1) (440 . 0))))
        (setq reset (entget e))
        (princ (list col (cdr (assoc 6 after)) (cdr (assoc 370 after))
                     (cdr (assoc 420 after)) (cdr (assoc 440 after)) (cdr (assoc 11 after))
                     (cdr (assoc 62 reset)) (cdr (assoc 6 reset)) (cdr (assoc 370 reset))
                     (assoc 440 reset))))"#;
    let out = cli(&["run", "--metric", "--cmd", r#"linetype {"load":"*"}"#, "--script", &script.replace('\n', " ")]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {err}", out.status);
    assert!(err.lines().any(|line| line == "(3 CENTER 50 255 33554559 (10.0 5.0 0.0) nil nil nil nil)"), "{err}");
}

/// Headless `cadcraft-cli run` loads Startup Suite routines from `<config-dir>/startup-suite.json`
/// and supports managing the list through `appload {"startup": ...}`.
#[test]
fn headless_cli_manages_and_autoloads_startup_suite() {
    let dir = std::env::temp_dir().join(format!("cadcraft-cli-startup-suite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = dir.join("cfg");
    let routine = dir.join("boot.lsp");
    std::fs::write(&routine, "(princ \"boot-loaded\\n\") (defun c:bootping () (princ \"boot-ok\") (princ))").unwrap();

    let cfg_s = cfg.to_string_lossy().to_string();
    let add_params = serde_json::json!({"startup": "add", "path": routine.to_string_lossy()}).to_string();
    let add_out = cli(&["run", "--metric", "--config-dir", &cfg_s, "--cmd", &format!("appload {add_params}")]);
    assert!(add_out.status.success(), "{:?}: {}", add_out.status, String::from_utf8_lossy(&add_out.stderr));
    assert!(cfg.join("startup-suite.json").is_file(), "startup-suite.json persisted in config dir");

    // A second headless run with the same config dir auto-loads `boot.lsp` before running the script.
    let run_out = cli(&["run", "--metric", "--config-dir", &cfg_s, "--script", "BOOTPING"]);
    let err = String::from_utf8_lossy(&run_out.stderr);
    assert!(run_out.status.success(), "{:?}: {err}", run_out.status);
    assert_eq!(err.lines().filter(|line| *line == "boot-loaded").count(), 1, "{err}");
    assert!(err.lines().any(|line| line == "boot-ok"), "{err}");

    // Switching to a new drawing mid-script autoloads the Startup Suite again (exact count == 2).
    let mid_out = cli(&["run", "--metric", "--config-dir", &cfg_s, "--script", "NEW\nBOOTPING"]);
    let mid_err = String::from_utf8_lossy(&mid_out.stderr);
    assert!(mid_out.status.success(), "{:?}: {mid_err}", mid_out.status);
    assert_eq!(mid_err.lines().filter(|line| *line == "boot-loaded").count(), 2, "{mid_err}");
    assert!(mid_err.lines().any(|line| line == "boot-ok"), "{mid_err}");

    // Same-line drawing switch + command (`NEW BOOTPING`) also autoloads into the new drawing (count == 2).
    let same_line_out = cli(&["run", "--metric", "--config-dir", &cfg_s, "--script", "NEW BOOTPING"]);
    let same_line_err = String::from_utf8_lossy(&same_line_out.stderr);
    assert!(same_line_out.status.success(), "{:?}: {same_line_err}", same_line_out.status);
    assert_eq!(same_line_err.lines().filter(|line| *line == "boot-loaded").count(), 2, "{same_line_err}");
    assert!(same_line_err.lines().any(|line| line == "boot-ok"), "{same_line_err}");

    // With `--config-dir=""` (isolated), Startup Suite is not loaded.
    let iso_out = cli(&["run", "--metric", "--config-dir=", "--script", "BOOTPING"]);
    let iso_err = String::from_utf8_lossy(&iso_out.stderr);
    assert!(!iso_err.lines().any(|line| line == "boot-ok"), "{iso_err}");

    // A user's own relative `(load ...)` in a CLI script keeps resolving from the working folder,
    // both when `<config-dir>/support` does not exist and when it does.
    let work = dir.join("work");
    std::fs::create_dir_all(work.join("a")).unwrap();
    std::fs::write(work.join("a").join("helper.lsp"), "(princ \"HELPER-OK\")").unwrap();
    for create_support in [false, true] {
        if create_support {
            std::fs::create_dir_all(cfg.join("support")).unwrap();
        }
        let rel_out = std::process::Command::new(env!("CARGO_BIN_EXE_cadcraft-cli"))
            .current_dir(&work)
            .args(["run", "--metric", "--config-dir", &cfg_s, "--script", "(load \"a/helper\")"])
            .output()
            .expect("cadcraft-cli failed to start");
        let rel_err = String::from_utf8_lossy(&rel_out.stderr);
        assert!(rel_out.status.success(), "support={create_support}: {rel_err}");
        assert!(rel_err.lines().any(|line| line == "HELPER-OK"), "support={create_support}: {rel_err}");
    }

    let _ = std::fs::remove_dir_all(&dir);
}
