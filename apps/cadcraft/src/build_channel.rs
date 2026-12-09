//! The build-time nightly identity shared by the build script and its pure regression tests.
pub fn is_nightly_version(version: &str) -> bool {
    let Some((base, suffix)) = version.split_once("-nightly.") else { return false };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let base: Vec<_> = base.split('.').collect();
    let parts: Vec<_> = suffix.split('.').collect();
    base.len() == 3
        && base.iter().all(|s| digits(s))
        && parts.len() == 4
        && parts[0].len() == 8
        && digits(parts[0])
        && digits(parts[1])
        && digits(parts[2])
        && parts[3].strip_prefix('g').is_some_and(|sha| sha.len() == 12 && sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}
/// Whether `label` can follow `+` in a version, as SemVer build metadata: dot-separated, non-empty
/// parts of ASCII letters, digits and hyphens.
pub fn is_build_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 40
        && label.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}
/// The version a build reports. A Nightly reports its prepared feed identity and takes no label.
/// Any other build reports the crate version, followed by `+<label>` when the packager gives the
/// build a label (`CADCRAFT_BUILD_LABEL`, for example `custom.1015` in a downstream build); an
/// empty label counts as none, like an unset CI input.
pub fn built_version(nightly: bool, crate_version: &str, feed_identity: Option<&str>, label: Option<&str>) -> Result<String, &'static str> {
    let label = label.filter(|l| !l.is_empty());
    if nightly {
        if label.is_some() {
            return Err("CADCRAFT_BUILD_LABEL is for downstream builds, not for a nightly-v1 build");
        }
        return match feed_identity {
            Some(version) if is_nightly_version(version) => Ok(version.to_string()),
            _ => Err("nightly-v1 requires an explicit CADCRAFT_VERSION feed identity"),
        };
    }
    match label {
        None => Ok(crate_version.to_string()),
        Some(l) if is_build_label(l) => Ok(format!("{crate_version}+{l}")),
        Some(_) => Err("CADCRAFT_BUILD_LABEL must be dot-separated parts of ASCII letters, digits and hyphens"),
    }
}
pub fn windows_icon_path(nightly: bool) -> &'static str {
    if nightly { "../../assets/app-icon/cadcraft-nightly.ico" } else { "../../assets/app-icon/cadcraft.ico" }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_downstream_label_follows_the_crate_version_and_nothing_else_changes() {
        // Official builds, and a CI input left empty: the crate version, as before.
        assert_eq!(built_version(false, "0.21.0", None, None).unwrap(), "0.21.0");
        assert_eq!(
            built_version(false, "0.21.0", Some("0.21.1015"), Some("")).unwrap(),
            "0.21.0",
            "CADCRAFT_VERSION never changes the shown version of a stable build"
        );
        // A labelled build is the crate version plus build metadata.
        assert_eq!(built_version(false, "0.21.0", None, Some("custom.1015")).unwrap(), "0.21.0+custom.1015");
        // A Nightly keeps its identity and refuses a label instead of mislabelling itself.
        let nightly = "0.23.1-nightly.20261120.17.1.gabcdef012345";
        assert_eq!(built_version(true, "0.23.1", Some(nightly), None).unwrap(), nightly);
        assert!(built_version(true, "0.23.1", Some(nightly), Some("custom.1")).is_err());
        assert!(built_version(true, "0.23.1", None, None).is_err());
    }

    #[test]
    fn a_label_cannot_inject_a_path_or_a_build_directive() {
        for ok in ["custom", "custom.1015", "a-b.2"] {
            assert!(is_build_label(ok), "{ok:?}");
        }
        for bad in ["", ".", "a..b", "a.", ".a", "a b", "a+b", "../x", "x/y", "a\ncargo:rustc-cfg=other", "ü", &"a".repeat(41)] {
            assert!(!is_build_label(bad), "{bad:?}");
            assert!(built_version(false, "0.21.0", None, Some(bad)).is_err() || bad.is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn windows_resource_uses_the_flavor_specific_icon_without_changing_stable() {
        assert_eq!(windows_icon_path(false), "../../assets/app-icon/cadcraft.ico");
        assert_eq!(windows_icon_path(true), "../../assets/app-icon/cadcraft-nightly.ico");
    }

    #[test]
    fn explicit_feed_identity_is_required_for_a_nightly_build() {
        assert!(is_nightly_version("0.23.1-nightly.20261120.17.1.gabcdef012345"));
        for invalid in [
            "",
            "0.23.1",
            "0.23.1-nightly",
            "0.23.1-nightly.20261120",
            "0.23.1-nightly.20261120.17.1.gABCDEF012345",
            "0.23.1-nightly.20261120.17.1.gabcdef012345\n",
        ] {
            assert!(!is_nightly_version(invalid), "{invalid:?}");
        }
    }
    #[test]
    fn version_cannot_inject_a_path_or_an_extra_build_directive() {
        for invalid in [
            "../0.23.1-nightly.20261120.1.1.gabcdef012345",
            "0.23.1-nightly.20261120.1.1.gabcdef012345/other",
            "0.23.1-nightly.20261120.1.1.gabcdef012345\ncargo:rustc-cfg=other",
        ] {
            assert!(!is_nightly_version(invalid));
        }
    }
}
