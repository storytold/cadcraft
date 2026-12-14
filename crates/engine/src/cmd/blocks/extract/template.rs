//! Versioned `.dxe` extraction template serialization and validation.

use cadcraft_doc::DataExtractionSpec;
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::cmd::bad;

/// Most bytes read from a `.dxe` template file (1 MiB).
#[cfg(not(target_arch = "wasm32"))]
const MAX_TEMPLATE_BYTES: usize = 1 << 20;

const DXE_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct DxeTemplate {
    version: u32,
    spec: DataExtractionSpec,
}

/// Load a `.dxe` JSON extraction template under `file_access` and `capped_read`.
pub(super) fn load_template(path: &str) -> Result<DataExtractionSpec> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        Err(bad("dataextraction", "templates can't be read in the browser"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let id = "dataextraction";
        let p = std::path::Path::new(path);
        crate::file_access::check_read(p).map_err(|e| bad(id, e))?;
        let bytes = crate::capped_read::read_capped(p, MAX_TEMPLATE_BYTES).map_err(|e| bad(id, format!("{path}: {e}")))?;
        let tpl: DxeTemplate = serde_json::from_slice(&bytes).map_err(|e| bad(id, format!("{path}: invalid .dxe template: {e}")))?;
        if tpl.version != DXE_VERSION {
            return Err(bad(id, format!("{path}: unsupported .dxe template version {} (expected {DXE_VERSION})", tpl.version)));
        }
        tpl.spec.sanitize().ok_or_else(|| bad(id, format!("{path}: extraction template exceeds field or item limits")))
    }
}

/// Save `spec` atomically as a versioned `.dxe` JSON template under `file_access`.
pub(super) fn save_template(path: &str, spec: &DataExtractionSpec) -> Result<()> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (path, spec);
        Err(bad("dataextraction", "templates can't be saved in the browser"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let id = "dataextraction";
        let p = std::path::Path::new(path);
        crate::file_access::check_write(p).map_err(|e| bad(id, e))?;
        let spec = spec.clone().sanitize().ok_or_else(|| bad(id, format!("{path}: extraction template exceeds field or item limits")))?;
        let tpl = DxeTemplate { version: DXE_VERSION, spec };
        let json = serde_json::to_vec_pretty(&tpl).map_err(|e| bad(id, format!("{path}: {e}")))?;
        if json.len() > MAX_TEMPLATE_BYTES {
            return Err(bad(id, format!("{path}: template exceeds {MAX_TEMPLATE_BYTES} bytes")));
        }
        crate::atomic_write::write_atomic(p, &json).map_err(|e| bad(id, format!("{path}: {e}")))
    }
}
