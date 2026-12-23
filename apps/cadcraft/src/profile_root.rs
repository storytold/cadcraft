//! CADCraft's `craft-nightly` isolation specification: stable paths, environment fence,
//! portable-mode markers, folder-only entries, and platform-specific forbidden roots.

use std::ffi::OsString;
use std::path::PathBuf;

use craft_nightly::AppProfileSpec;

use crate::portable::PORTABLE_MARKER;

pub const APP_ID: &str = "cadcraft";

/// The app id eframe derives stable's storage folder from (`main.rs` `persistence_path`).
const STABLE_PACKAGE_ID: &str = "ai.storyteller.cadcraft";

/// The app id of the nightly bundle (`packaging/linux/flatpak-bundle.sh`).
const NIGHTLY_PACKAGE_ID: &str = "ai.storyteller.cadcraft.nightly";

const STABLE_DIR_NAMES: &[&str] = &["CADCraft", "cadcraft"];
const FORBIDDEN_ENV_VARS: &[&str] = &["CADCRAFT_CONFIG_DIR"];
const PORTABLE_MARKERS: &[&str] = &[PORTABLE_MARKER];
const FOLDER_ONLY_ENTRIES: &[&str] = &["autosave", "logs", "support", "single-instance", "plotters", "crash-reports"];

/// Builds CADCraft's `craft-nightly` isolation specification from the current process environment.
pub fn spec() -> AppProfileSpec {
    spec_with_env(|key| std::env::var_os(key))
}

fn spec_with_env(env: impl Fn(&str) -> Option<OsString>) -> AppProfileSpec {
    AppProfileSpec {
        app_id: APP_ID,
        display_name: "CADCraft",
        stable_dir_names: STABLE_DIR_NAMES,
        stable_package_id: STABLE_PACKAGE_ID,
        nightly_package_id: NIGHTLY_PACKAGE_ID,
        profile_root_env: None,
        forbidden_env_vars: FORBIDDEN_ENV_VARS,
        portable_markers: PORTABLE_MARKERS,
        folder_only_entries: FOLDER_ONLY_ENTRIES,
        extra_forbidden_roots: extra_forbidden_roots(&env),
    }
}

fn extra_forbidden_roots(env: &impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(target_os = "windows")]
    {
        // The MSI's per-machine install folder (`cadcraft.wxs`).
        for key in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = non_empty_abs(env, key) {
                roots.push(base.join("ArtCraft").join("CADCraft"));
            }
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        roots.extend(["/usr/bin/cadcraft", "/usr/local/bin/cadcraft", "/opt/cadcraft"].map(PathBuf::from));
        // The stable Flatpak keeps its data in its own per-app folder.
        if let Some(home) = non_empty_abs(env, "HOME") {
            roots.push(home.join(".var/app/ai.storyteller.cadcraft"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = non_empty_abs(env, "HOME") {
            let library = home.join("Library");
            roots.push(library.join("Preferences/ai.storyteller.cadcraft.plist"));
            roots.push(library.join("Saved Application State/ai.storyteller.cadcraft.savedState"));
            roots.push(home.join("Applications/CADCraft.app"));
        }
        roots.push(PathBuf::from("/Applications/CADCraft.app"));
    }
    roots
}

fn non_empty_abs(env: &impl Fn(&str) -> Option<OsString>, key: &str) -> Option<PathBuf> {
    let value = env(key).filter(|v| !v.is_empty())?;
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use craft_nightly::{AppProfileSpec, ProfileError, validate_and_prepare_root};

    use super::{
        APP_ID, FOLDER_ONLY_ENTRIES, FORBIDDEN_ENV_VARS, NIGHTLY_PACKAGE_ID, PORTABLE_MARKERS, STABLE_DIR_NAMES, STABLE_PACKAGE_ID, spec,
        spec_with_env,
    };

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = loop {
                let candidate = std::env::temp_dir().join(format!(
                    "cadcraft-profile-spec-{}-{}-{label}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match std::fs::create_dir(&candidate) {
                    Ok(()) => break std::fs::canonicalize(candidate).unwrap(),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("cannot create temp dir: {error}"),
                }
            };
            Self(root)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The real spec without its environment fence, for the tests of the folder checks: that fence runs
    /// first, and the shell running the tests may set `CADCRAFT_CONFIG_DIR`.
    fn folder_check_spec() -> AppProfileSpec {
        AppProfileSpec { forbidden_env_vars: &[], ..spec() }
    }

    #[test]
    fn spec_preserves_cadcraft_isolation_constants_and_extra_forbidden_roots() {
        let mut env = BTreeMap::<String, OsString>::new();
        #[cfg(target_os = "windows")]
        env.insert("ProgramFiles".into(), OsString::from(r"C:\Program Files"));
        #[cfg(not(target_os = "windows"))]
        env.insert("HOME".into(), OsString::from("/home/tester"));

        let s = spec_with_env(|key| env.get(key).cloned());
        assert_eq!(s.app_id, APP_ID);
        assert_eq!(s.display_name, "CADCraft");
        assert_eq!(s.stable_dir_names, STABLE_DIR_NAMES);
        assert_eq!(s.stable_package_id, STABLE_PACKAGE_ID);
        assert_eq!(s.nightly_package_id, NIGHTLY_PACKAGE_ID);
        assert_eq!(s.profile_root_env, None);
        assert_eq!(s.forbidden_env_vars, FORBIDDEN_ENV_VARS);
        assert_eq!(s.portable_markers, PORTABLE_MARKERS);
        assert_eq!(s.folder_only_entries, FOLDER_ONLY_ENTRIES);

        #[cfg(target_os = "windows")]
        assert!(s.extra_forbidden_roots.contains(&PathBuf::from(r"C:\Program Files\ArtCraft\CADCraft")));
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            assert!(s.extra_forbidden_roots.contains(&PathBuf::from("/usr/bin/cadcraft")));
            assert!(s.extra_forbidden_roots.contains(&PathBuf::from("/usr/local/bin/cadcraft")));
            assert!(s.extra_forbidden_roots.contains(&PathBuf::from("/opt/cadcraft")));
            assert!(s.extra_forbidden_roots.contains(&PathBuf::from("/home/tester/.var/app/ai.storyteller.cadcraft")));
        }
        #[cfg(target_os = "macos")]
        {
            assert!(s.extra_forbidden_roots.contains(&PathBuf::from("/home/tester/Library/Preferences/ai.storyteller.cadcraft.plist")));
            assert!(
                s.extra_forbidden_roots.contains(&PathBuf::from("/home/tester/Library/Saved Application State/ai.storyteller.cadcraft.savedState"))
            );
            assert!(s.extra_forbidden_roots.contains(&PathBuf::from("/home/tester/Applications/CADCraft.app")));
            assert!(s.extra_forbidden_roots.contains(&PathBuf::from("/Applications/CADCraft.app")));
        }
    }

    #[test]
    fn nightly_profile_reopens_with_saved_state_and_enforces_folder_only_entries() {
        let temp = TempDir::new("reopen");
        let private = temp.0.join("nightly-profile");
        let s = folder_check_spec();

        let canonical = validate_and_prepare_root(&private, &s).unwrap();
        assert_eq!(canonical, private);

        for name in ["app.ron", "nightly-session.lock", "nightly-session.json"] {
            std::fs::write(private.join(name), b"saved profile data").unwrap();
        }
        for name in FOLDER_ONLY_ENTRIES {
            std::fs::create_dir(private.join(name)).unwrap();
        }
        assert_eq!(validate_and_prepare_root(&private, &s).unwrap(), private);
        for name in ["app.ron", "nightly-session.lock", "nightly-session.json"] {
            assert_eq!(std::fs::read(private.join(name)).unwrap(), b"saved profile data", "{name} changed when reopening");
        }

        for name in FOLDER_ONLY_ENTRIES {
            let path = private.join(name);
            std::fs::remove_dir(&path).unwrap();
            std::fs::write(&path, b"not a directory").unwrap();
            assert!(matches!(validate_and_prepare_root(&private, &s), Err(ProfileError::ExpectedDirectoryEntry(_))), "{name} must stay a directory");
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
        }
    }

    #[test]
    fn a_non_directory_profile_stops_startup_without_installing_a_profile() {
        let temp = TempDir::new("invalid-root");
        let root = temp.0.join("ordinary-file");
        std::fs::write(&root, b"existing file").unwrap();
        let argv = craft_nightly::launch_arguments(&root, &[]);
        assert!(craft_nightly::current().is_none());
        let result = crate::launch_profile::prepare(craft_nightly::BuildFlavor::NightlyV1, argv);
        // Startup uses the real spec, so a set `CADCRAFT_CONFIG_DIR` stops it before the folder is checked.
        if std::env::var_os("CADCRAFT_CONFIG_DIR").is_some() {
            assert!(matches!(result, Err(ProfileError::ForbiddenEnvVar("CADCRAFT_CONFIG_DIR"))));
        } else {
            assert!(matches!(result, Err(ProfileError::NotADirectory(_))));
        }
        assert!(craft_nightly::current().is_none());
        assert_eq!(std::fs::read(root).unwrap(), b"existing file");
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_inside_profile_root_are_refused() {
        let temp = TempDir::new("symlink");
        let outside = temp.0.join("outside");
        let private = temp.0.join("nightly-profile");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&private).unwrap();
        std::os::unix::fs::symlink(outside.join("target"), private.join("autosave")).unwrap();

        let err = validate_and_prepare_root(&private, &folder_check_spec()).unwrap_err();
        assert!(matches!(err, ProfileError::SymlinkEntry(_)), "unexpected error: {err}");
    }
}
