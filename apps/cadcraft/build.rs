//! Windows only: embed the app icon and version info into `cadcraft.exe`. Elsewhere a no-op.
//!
//! The build channel comes from `CADCRAFT_BUILD_CHANNEL`: `nightly-v1` compiles a Nightly build
//! with its own icon and version, `stable`/unset is the stable build, and anything else is refused
//! rather than silently producing a stable binary with a nightly name.

#[path = "src/build_channel.rs"]
mod build_channel;

/// Asks Windows for version 6 of its common controls. The `.exe` of a GNU-toolchain build imports the
/// task dialog functions `winsafe` declares, and only version 6 has those: without this the app ends
/// before `main` with 0xC0000139 (entry point not found).
const COMMON_CONTROLS_6: &str = include_str!("../../packaging/windows/common-controls.manifest");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/build_channel.rs");
    println!("cargo:rerun-if-changed=../../packaging/windows/common-controls.manifest");
    println!("cargo:rerun-if-changed=../../assets/app-icon/cadcraft.ico");
    println!("cargo:rerun-if-changed=../../assets/app-icon/cadcraft-nightly.ico");
    println!("cargo:rerun-if-env-changed=CADCRAFT_REQUIRE_WINRES");
    println!("cargo:rerun-if-env-changed=CADCRAFT_BUILD_SHA");
    println!("cargo:rerun-if-env-changed=CADCRAFT_BUILD_CHANNEL");
    println!("cargo:rerun-if-env-changed=CADCRAFT_VERSION");
    println!("cargo:rerun-if-env-changed=CADCRAFT_BUILD_LABEL");
    println!("cargo:rustc-check-cfg=cfg(cadcraft_nightly_v1)");
    let nightly = match std::env::var("CADCRAFT_BUILD_CHANNEL").as_deref() {
        Ok("nightly-v1") => {
            println!("cargo:rustc-cfg=cadcraft_nightly_v1");
            true
        }
        // An empty value (an unset CI input) means the default stable build.
        Ok("stable" | "") | Err(std::env::VarError::NotPresent) => false,
        _ => {
            eprintln!("unsupported CADCRAFT_BUILD_CHANNEL (expected stable or nightly-v1)");
            std::process::exit(1);
        }
    };
    // The version the build reports: the prepared feed identity for a nightly (refused when it is
    // missing or is not a nightly identity), the crate version otherwise, followed by
    // `+<label>` when a downstream build sets CADCRAFT_BUILD_LABEL.
    let crate_version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let feed_identity = std::env::var("CADCRAFT_VERSION").ok();
    let label = std::env::var("CADCRAFT_BUILD_LABEL").ok();
    let built_version = match build_channel::built_version(nightly, &crate_version, feed_identity.as_deref(), label.as_deref()) {
        Ok(version) => version,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(1);
        }
    };
    println!("cargo:rustc-env=CADCRAFT_BUILT_VERSION={built_version}");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(build_channel::windows_icon_path(nightly))
        .set("ProductName", if nightly { "CADCraft Nightly" } else { "CADCraft" })
        .set("FileDescription", if nightly { "CADCraft Nightly computer-aided design" } else { "CADCraft computer-aided design" })
        .set("CompanyName", "Learning Machines LLC")
        .set("LegalCopyright", "Copyright (c) 2026 ArtCraft Team and the CADCraft contributors. MIT OR Apache-2.0.")
        .set("OriginalFilename", "cadcraft.exe")
        .set("InternalName", "cadcraft");
    if nightly {
        // The Launcher verifies the PE ProductVersion against the exact feed identity, not FileVersion.
        res.set("ProductVersion", &built_version);
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        res.set_manifest(COMMON_CONTROLS_6);
    }
    if let Err(e) = res.compile() {
        if std::env::var_os("CADCRAFT_REQUIRE_WINRES").is_some() {
            eprintln!("embedding Windows resources failed: {e}");
            std::process::exit(1);
        }
        println!("cargo:warning=cadcraft.exe built without icon/version resources: {e}");
    }
}
