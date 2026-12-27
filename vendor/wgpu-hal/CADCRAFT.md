# wgpu-hal 30.0.1, patched for CADCraft

A copy of [`wgpu-hal` 30.0.1](https://crates.io/crates/wgpu-hal/30.0.1) (MIT OR Apache-2.0, see
`LICENSE.*`), used through `[patch.crates-io]` in the workspace `Cargo.toml`. Every file is the
published crate unchanged except `src/metal/adapter.rs` and this note.

## The change

`src/metal/adapter.rs`, `accepted_msl_version`: the Metal shading language version is no longer
taken from the macOS version alone. A tiny kernel is compiled with each version up to the OS's,
newest first, and the first one the system's Metal compiler accepts is used. If none is accepted,
the OS's version is kept, as upstream does. The same patch is in storytold/craft-anything
`vendor/wgpu-hal`.

## Why

On Macs with older GPUs running a newer macOS than Apple ships for them (OpenCore Legacy Patcher),
macOS 15 makes wgpu ask for `-std=metal3.2` while the Metal compiler stops at 3.1 or earlier. Every
shader fails, the device is lost and CADCraft exits before its window opens (storytold/cadcraft#1631;
upstream gfx-rs/wgpu#10687, closed with no fix on trunk; open fix proposal gfx-rs/wgpu#10725).

## Removing it

Delete this directory and its `[patch.crates-io]` entry once a released wgpu picks a Metal version the
compiler accepts. `wgpu_hal_is_the_patched_copy` (`crates/ui-egui/src/gpu.rs`) fails when a wgpu bump
leaves this copy unused, so the patch can't be dropped by accident: either port the change to the new
version or confirm upstream fixed it and remove the copy and the test together.
