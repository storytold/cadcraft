mod block_resources;
mod cli;
mod dash_limit_note;
mod drafting_spacing;
mod dxf_lost_note;
mod empty_model_layouts;
mod help;
mod lisp_script;
// DWG output needs craft-dwg's bridge.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod ltype_dwg_note;
mod mcp_connect;
mod pdf_import;
// The corpus holds DWG drawings, which need craft-dwg's bridge.
#[cfg(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64"))))]
mod roundtrip_baseline;
mod run_connect;
mod send;
mod skipped_records;
mod template;
mod undrawn_entities;
mod usage;
