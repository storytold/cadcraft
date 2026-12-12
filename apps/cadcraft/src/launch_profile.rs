//! Nightly-v1 bootstrap powered by `craft-nightly`: selected before logging, updates, fonts, or
//! saved state. Direct nightly launches self-isolate into `craft_nightly::canonical_profile_root`,
//! while explicit `--launch-profile nightly-v1 --profile-root <dir>` invocations keep their
//! launcher-supplied root. Stable launches retain their original arguments and directory policy.

use std::ffi::OsString;

use craft_nightly::{BuildFlavor, Launch, Profile, ProfileError, StartupOptions};

pub fn current() -> &'static Profile {
    craft_nightly::current().unwrap_or(&Profile::Stable)
}

pub fn prepare(flavor: BuildFlavor, args: impl IntoIterator<Item = OsString>) -> Result<Launch, ProfileError> {
    craft_nightly::prepare_launch(flavor, &crate::profile_root::spec(), args, &StartupOptions::new())
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use craft_nightly::{BuildFlavor, NIGHTLY_V1_CONTRACT, Profile, ProfileError, StartupOptions, canonical_profile_root, parse_startup};

    use crate::profile_root::{APP_ID, spec};

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    fn absolute() -> &'static str {
        if cfg!(windows) { r"C:\NightlyData\profiles\cadcraft" } else { "/nightly-data/profiles/cadcraft" }
    }

    #[test]
    fn direct_nightly_launch_self_isolates_into_canonical_root_and_preserves_user_args() {
        let expected_root = canonical_profile_root(APP_ID).unwrap();
        let launch = parse_startup(BuildFlavor::NightlyV1, &spec(), args(&["--sample", "plan.dxf"]), &StartupOptions::new()).unwrap();
        assert_eq!(launch.profile, Profile::NightlyV1(expected_root));
        assert!(launch.profile.is_nightly());
        assert_eq!(launch.passthrough_args, args(&["--sample", "plan.dxf"]));
        assert!(!launch.is_version_query());
    }

    #[test]
    fn explicit_launcher_flags_override_canonical_root_and_forward_passthrough_args() {
        let argv = args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--", "drawing with spaces.dxf"]);
        let launch = parse_startup(BuildFlavor::NightlyV1, &spec(), argv, &StartupOptions::new()).unwrap();
        assert_eq!(launch.profile, Profile::NightlyV1(PathBuf::from(absolute())));
        assert_eq!(launch.passthrough_args, args(&["drawing with spaces.dxf"]));
        assert!(!launch.is_version_query());
    }

    #[test]
    fn stable_arguments_are_unchanged_and_nightly_flags_are_refused() {
        for argv in [args(&[]), args(&["--new-window", "a.dxf"]), args(&["--", "--launch-profile", "file.dxf"])] {
            let launch = parse_startup(BuildFlavor::Stable, &spec(), argv.clone(), &StartupOptions::new()).unwrap();
            assert_eq!(launch.profile, Profile::Stable);
            assert_eq!(launch.passthrough_args, argv);
        }
        let nightly = args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--"]);
        assert!(matches!(parse_startup(BuildFlavor::Stable, &spec(), nightly, &StartupOptions::new()), Err(ProfileError::NightlyFlagsInStableBuild)));
    }

    #[test]
    fn malformed_nightly_flags_are_refused() {
        let s = spec();
        for argv in [
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT]),
            args(&["--profile-root", absolute()]),
            args(&["--launch-profile", "future-v2", "--profile-root", absolute(), "--"]),
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--"]),
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), "--profile-root", absolute(), "--"]),
            args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", "", "--"]),
            args(&["--new-window", "--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute()]),
        ] {
            assert!(parse_startup(BuildFlavor::NightlyV1, &s, argv, &StartupOptions::new()).is_err());
        }
    }

    #[test]
    fn launcher_and_direct_version_queries_are_recognized() {
        let s = spec();
        for flag in ["--version", "-V"] {
            let direct = parse_startup(BuildFlavor::NightlyV1, &s, args(&[flag]), &StartupOptions::new()).unwrap();
            assert!(direct.is_version_query(), "direct {flag}");

            let launcher = parse_startup(
                BuildFlavor::NightlyV1,
                &s,
                args(&["--launch-profile", NIGHTLY_V1_CONTRACT, "--profile-root", absolute(), flag]),
                &StartupOptions::new(),
            )
            .unwrap();
            assert!(launcher.is_version_query(), "launcher {flag}");
        }

        let file_named_version = parse_startup(BuildFlavor::NightlyV1, &s, args(&["--", "--version"]), &StartupOptions::new()).unwrap();
        assert!(!file_named_version.is_version_query());
    }
}
