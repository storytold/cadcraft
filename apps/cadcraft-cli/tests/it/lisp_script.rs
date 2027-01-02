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

/// NEW ends the routine without failing the run: what follows it in the routine is not run, and
/// the next line of the script is.
#[test]
fn a_routine_that_makes_a_drawing_ends_without_failing_the_run() {
    let script = r#"(progn (command "_.NEW") (princ "not run"))\n(princ "next line")"#;
    let out = cli(&["run", "--metric", "--script", script]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {err}", out.status);
    assert!(err.contains("Another drawing became current"), "{err}");
    assert!(!err.lines().any(|l| l == "not run") && err.lines().any(|l| l == "next line"), "{err}");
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
