//! `wasmi`-backed sandboxed WebAssembly execution engine for CADCraft plug-ins.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;
use wasmi::errors::LimiterError;
use wasmi::{Caller, Config, Engine, Error as WasmiError, Instance, Linker, Memory, Module, ResourceLimiter, Store, TrapCode};

use crate::manifest::{PluginManifest, validate_manifest};
use crate::{Limits, MAX_ECHO_BYTES, MAX_MANIFEST_BYTES, MAX_PAYLOAD_BYTES, MAX_RESULT_HANDLES, PluginError, PluginHost};

/// Exported linear memory name required by the ABI.
const EXPORT_MEMORY: &str = "memory";
const EXPORT_MANIFEST: &str = "cadcraft_manifest";
const EXPORT_ALLOC: &str = "cadcraft_alloc";
const EXPORT_DEALLOC: &str = "cadcraft_dealloc";
const EXPORT_RUN: &str = "cadcraft_run";
const HOST_MODULE: &str = "cadcraft_host";

/// JSON envelope returned by a guest's `cadcraft_run` export.
#[derive(Deserialize)]
#[serde(untagged)]
enum RunEnvelope {
    Ok { ok: Value },
    Err { err: String },
}

/// Build the shared `wasmi` engine with deterministic execution and fuel metering enabled.
pub(crate) fn build_engine() -> Engine {
    let mut cfg = Config::default();
    cfg.consume_fuel(true);
    Engine::new(&cfg)
}

/// Strict per-invocation memory and table limiter.
struct SandboxLimiter {
    max_memory_bytes: usize,
    max_table_elements: usize,
    memory_exceeded: bool,
}

impl ResourceLimiter for SandboxLimiter {
    fn memory_growing(&mut self, _current: usize, desired: usize, maximum: Option<usize>) -> Result<bool, LimiterError> {
        let cap = maximum.map_or(self.max_memory_bytes, |m| m.min(self.max_memory_bytes));
        if desired > cap {
            self.memory_exceeded = true;
            return Ok(false);
        }
        Ok(true)
    }

    fn table_growing(&mut self, _current: usize, desired: usize, maximum: Option<usize>) -> Result<bool, LimiterError> {
        let cap = maximum.map_or(self.max_table_elements, |m| m.min(self.max_table_elements));
        Ok(desired <= cap)
    }

    fn instances(&self) -> usize {
        1
    }

    fn tables(&self) -> usize {
        4
    }

    fn memories(&self) -> usize {
        1
    }
}

/// Host state attached to a single `wasmi::Store`.
struct StoreState<'a> {
    limiter: SandboxLimiter,
    host: Option<&'a mut dyn PluginHost>,
    results: BTreeMap<u32, Vec<u8>>,
    next_handle: u32,
    host_calls: u32,
    max_host_calls: u32,
    host_call_limit_hit: bool,
}

impl<'a> StoreState<'a> {
    fn new(limits: &Limits, host: Option<&'a mut dyn PluginHost>) -> Self {
        Self {
            limiter: SandboxLimiter { max_memory_bytes: limits.memory_bytes, max_table_elements: limits.table_elements, memory_exceeded: false },
            host,
            results: BTreeMap::new(),
            next_handle: 1,
            host_calls: 0,
            max_host_calls: limits.max_host_calls,
            host_call_limit_hit: false,
        }
    }

    fn charge_host_call(&mut self) -> Result<(), WasmiError> {
        if self.host_calls >= self.max_host_calls {
            self.host_call_limit_hit = true;
            return Err(WasmiError::new("host call limit exceeded"));
        }
        self.host_calls = self.host_calls.saturating_add(1);
        Ok(())
    }

    fn store_result(&mut self, bytes: Vec<u8>) -> Result<u32, WasmiError> {
        if self.results.len() >= MAX_RESULT_HANDLES {
            return Err(WasmiError::new("too many unread host result handles"));
        }
        let handle = self.next_handle;
        self.next_handle = self.next_handle.checked_add(1).ok_or_else(|| WasmiError::new("handle overflow"))?;
        self.results.insert(handle, bytes);
        Ok(handle)
    }
}

/// Unpack a guest `(ptr << 32) | len` return value.
fn unpack_ptr_len(packed: u64) -> (u32, u32) {
    let ptr = (packed >> 32) as u32;
    let len = (packed & 0xFFFF_FFFF) as u32;
    (ptr, len)
}

/// Safely read a bounded byte slice from guest linear memory.
fn read_guest_bytes(memory: &Memory, store: &impl wasmi::AsContext, ptr: u32, len: u32, max_len: usize) -> Result<Vec<u8>, PluginError> {
    let len = usize::try_from(len).map_err(|_| PluginError::InvalidGuestBuffer("length overflow".into()))?;
    if len > max_len {
        return Err(PluginError::InvalidGuestBuffer(format!("guest buffer {len} bytes exceeds limit {max_len}")));
    }
    let start = usize::try_from(ptr).map_err(|_| PluginError::InvalidGuestBuffer("pointer overflow".into()))?;
    let end = start.checked_add(len).ok_or_else(|| PluginError::InvalidGuestBuffer("address arithmetic overflow".into()))?;
    let data = memory.data(store);
    let slice = data
        .get(start..end)
        .ok_or_else(|| PluginError::InvalidGuestBuffer(format!("guest slice {start}..{end} out of bounds (memory {} bytes)", data.len())))?;
    Ok(slice.to_vec())
}

/// Safely read a bounded UTF-8 string from guest linear memory.
fn read_guest_str(memory: &Memory, store: &impl wasmi::AsContext, ptr: u32, len: u32, max_len: usize) -> Result<String, PluginError> {
    let bytes = read_guest_bytes(memory, store, ptr, len, max_len)?;
    String::from_utf8(bytes).map_err(|e| PluginError::InvalidGuestBuffer(format!("guest string is not valid UTF-8: {e}")))
}

/// Allocate a buffer in the guest and copy `bytes` into it.
fn write_guest_buf(
    instance: &Instance,
    memory: &Memory,
    store: &mut Store<StoreState<'_>>,
    bytes: &[u8],
    limits: &Limits,
) -> Result<(u32, u32), PluginError> {
    let len = u32::try_from(bytes.len()).map_err(|_| PluginError::InvalidGuestBuffer("payload exceeds u32".into()))?;
    if bytes.is_empty() {
        return Ok((0, 0));
    }
    let alloc = instance
        .get_typed_func::<u32, u32>(&*store, EXPORT_ALLOC)
        .map_err(|_| PluginError::InvalidModule(format!("missing required export `{EXPORT_ALLOC}(u32) -> u32`")))?;
    let ptr = alloc.call(&mut *store, len).map_err(|e| classify_error(e, store.data(), limits))?;
    if ptr == 0 {
        return Err(PluginError::InvalidGuestBuffer("guest allocator returned null pointer".into()));
    }
    let start = usize::try_from(ptr).map_err(|_| PluginError::InvalidGuestBuffer("pointer overflow".into()))?;
    let end = start.checked_add(bytes.len()).ok_or_else(|| PluginError::InvalidGuestBuffer("address arithmetic overflow".into()))?;
    let mem = memory.data_mut(store);
    let mem_len = mem.len();
    let dst = mem
        .get_mut(start..end)
        .ok_or_else(|| PluginError::InvalidGuestBuffer(format!("guest alloc {start}..{end} out of bounds (memory {mem_len} bytes)")))?;
    dst.copy_from_slice(bytes);
    Ok((ptr, len))
}

/// Best-effort guest buffer deallocation when `cadcraft_dealloc` is exported.
fn free_guest_buf(instance: &Instance, store: &mut Store<StoreState<'_>>, ptr: u32, len: u32) {
    if ptr == 0 || len == 0 {
        return;
    }
    if let Ok(dealloc) = instance.get_typed_func::<(u32, u32), ()>(&*store, EXPORT_DEALLOC) {
        let _ = dealloc.call(store, (ptr, len));
    }
}

/// Map a `wasmi` error into a structured [`PluginError`].
fn classify_error(err: WasmiError, state: &StoreState<'_>, limits: &Limits) -> PluginError {
    if state.host_call_limit_hit {
        return PluginError::HostCallLimitExceeded { limit: limits.max_host_calls };
    }
    if state.limiter.memory_exceeded {
        return PluginError::MemoryLimitExceeded;
    }
    if err.as_trap_code() == Some(TrapCode::OutOfFuel) {
        return PluginError::OutOfFuel { limit: limits.fuel_limit };
    }
    PluginError::GuestTrap(err.to_string())
}

fn caller_memory(caller: &mut Caller<'_, StoreState<'_>>) -> Result<Memory, WasmiError> {
    caller.get_export(EXPORT_MEMORY).and_then(|e| e.into_memory()).ok_or_else(|| WasmiError::new("guest missing `memory` export"))
}

/// Register the `cadcraft_host` ABI imports on a linker.
fn link_host(engine: &Engine) -> Result<Linker<StoreState<'_>>, PluginError> {
    let mut linker = Linker::new(engine);
    linker
        .func_wrap(
            HOST_MODULE,
            "exec",
            |mut caller: Caller<'_, StoreState<'_>>, cmd_ptr: u32, cmd_len: u32, p_ptr: u32, p_len: u32| -> Result<i32, WasmiError> {
                caller.data_mut().charge_host_call()?;
                let mem = caller_memory(&mut caller)?;
                let cmd = read_guest_str(&mem, &caller, cmd_ptr, cmd_len, 256).map_err(|e| WasmiError::new(e.to_string()))?;
                let params_str = read_guest_str(&mem, &caller, p_ptr, p_len, MAX_PAYLOAD_BYTES).map_err(|e| WasmiError::new(e.to_string()))?;
                let params: Value = if params_str.trim().is_empty() {
                    Value::Null
                } else {
                    serde_json::from_str(&params_str).map_err(|e| WasmiError::new(format!("invalid JSON params: {e}")))?
                };
                let res = match caller.data_mut().host.as_mut() {
                    Some(host) => host.exec(&cmd, &params),
                    None => Err("host exec is not available during manifest inspection".into()),
                };
                match res {
                    Ok(val) => {
                        let bytes = serde_json::to_vec(&val).map_err(|e| WasmiError::new(e.to_string()))?;
                        let handle = caller.data_mut().store_result(bytes)?;
                        i32::try_from(handle).map_err(|_| WasmiError::new("handle overflow"))
                    }
                    Err(msg) => {
                        let handle = caller.data_mut().store_result(msg.into_bytes())?;
                        let signed = i32::try_from(handle).map_err(|_| WasmiError::new("handle overflow"))?;
                        Ok(-signed)
                    }
                }
            },
        )
        .map_err(|e| PluginError::InvalidModule(e.to_string()))?;

    linker
        .func_wrap(HOST_MODULE, "host_info", |mut caller: Caller<'_, StoreState<'_>>| -> Result<i32, WasmiError> {
            caller.data_mut().charge_host_call()?;
            let info = match caller.data().host.as_ref() {
                Some(host) => host.host_info(),
                None => serde_json::json!({ "api_version": crate::ABI_VERSION }),
            };
            let bytes = serde_json::to_vec(&info).map_err(|e| WasmiError::new(e.to_string()))?;
            let handle = caller.data_mut().store_result(bytes)?;
            i32::try_from(handle).map_err(|_| WasmiError::new("handle overflow"))
        })
        .map_err(|e| PluginError::InvalidModule(e.to_string()))?;

    linker
        .func_wrap(HOST_MODULE, "result_len", |caller: Caller<'_, StoreState<'_>>, handle: u32| -> u32 {
            caller.data().results.get(&handle).and_then(|v| u32::try_from(v.len()).ok()).unwrap_or(0)
        })
        .map_err(|e| PluginError::InvalidModule(e.to_string()))?;

    linker
        .func_wrap(
            HOST_MODULE,
            "result_read",
            |mut caller: Caller<'_, StoreState<'_>>, handle: u32, out_ptr: u32, out_cap: u32| -> Result<u32, WasmiError> {
                let Some(bytes) = caller.data_mut().results.remove(&handle) else {
                    return Ok(0);
                };
                let cap = usize::try_from(out_cap).map_err(|_| WasmiError::new("cap overflow"))?;
                let n = bytes.len().min(cap);
                let mem = caller_memory(&mut caller)?;
                let start = usize::try_from(out_ptr).map_err(|_| WasmiError::new("pointer overflow"))?;
                let end = start.checked_add(n).ok_or_else(|| WasmiError::new("address overflow"))?;
                let dst = mem.data_mut(&mut caller).get_mut(start..end).ok_or_else(|| WasmiError::new("result_read buffer out of bounds"))?;
                if let Some(src) = bytes.get(..n) {
                    dst.copy_from_slice(src);
                }
                u32::try_from(n).map_err(|_| WasmiError::new("length overflow"))
            },
        )
        .map_err(|e| PluginError::InvalidModule(e.to_string()))?;

    linker
        .func_wrap(HOST_MODULE, "echo", |mut caller: Caller<'_, StoreState<'_>>, ptr: u32, len: u32| -> Result<(), WasmiError> {
            caller.data_mut().charge_host_call()?;
            let mem = caller_memory(&mut caller)?;
            let text = read_guest_str(&mem, &caller, ptr, len, MAX_ECHO_BYTES).map_err(|e| WasmiError::new(e.to_string()))?;
            if let Some(host) = caller.data_mut().host.as_mut() {
                host.echo(&text);
            }
            Ok(())
        })
        .map_err(|e| PluginError::InvalidModule(e.to_string()))?;

    Ok(linker)
}

/// Compile a WebAssembly binary, verify required exports and read its manifest in a fresh sandbox.
pub(crate) fn compile_and_read_manifest(engine: &Engine, bytes: &[u8], limits: &Limits) -> Result<(Module, PluginManifest), PluginError> {
    let module = Module::new(engine, bytes).map_err(|e| PluginError::InvalidModule(e.to_string()))?;
    let linker = link_host(engine)?;
    let mut store = Store::new(engine, StoreState::new(limits, None));
    store.limiter(|s| &mut s.limiter);
    store.set_fuel(limits.fuel_limit).map_err(|e| PluginError::InvalidModule(e.to_string()))?;
    let instance = linker.instantiate_and_start(&mut store, &module).map_err(|e| classify_error(e, store.data(), limits))?;
    let memory =
        instance.get_memory(&store, EXPORT_MEMORY).ok_or_else(|| PluginError::InvalidModule(format!("missing required export `{EXPORT_MEMORY}`")))?;
    // Verify required runtime exports exist up front so bad modules fail at load time.
    let _ = instance
        .get_typed_func::<u32, u32>(&store, EXPORT_ALLOC)
        .map_err(|_| PluginError::InvalidModule(format!("missing required export `{EXPORT_ALLOC}(u32) -> u32`")))?;
    let _ = instance
        .get_typed_func::<(u32, u32, u32, u32), u64>(&store, EXPORT_RUN)
        .map_err(|_| PluginError::InvalidModule(format!("missing required export `{EXPORT_RUN}(u32, u32, u32, u32) -> u64`")))?;
    let manifest_fn = instance
        .get_typed_func::<(), u64>(&store, EXPORT_MANIFEST)
        .map_err(|_| PluginError::InvalidModule(format!("missing required export `{EXPORT_MANIFEST}() -> u64`")))?;
    let packed = manifest_fn.call(&mut store, ()).map_err(|e| classify_error(e, store.data(), limits))?;
    let (ptr, len) = unpack_ptr_len(packed);
    let raw = read_guest_str(&memory, &store, ptr, len, MAX_MANIFEST_BYTES)?;
    let manifest: PluginManifest = serde_json::from_str(&raw).map_err(|e| PluginError::InvalidManifest(e.to_string()))?;
    validate_manifest(&manifest)?;
    Ok((module, manifest))
}

/// Instantiate a compiled plug-in module in a fresh sandbox and invoke one command.
pub(crate) fn invoke_command(
    engine: &Engine,
    module: &Module,
    command: &str,
    params: &Value,
    host: &mut dyn PluginHost,
    limits: &Limits,
) -> Result<Value, PluginError> {
    let linker = link_host(engine)?;
    let mut store = Store::new(engine, StoreState::new(limits, Some(host)));
    store.limiter(|s| &mut s.limiter);
    store.set_fuel(limits.fuel_limit).map_err(|e| PluginError::InvalidModule(e.to_string()))?;
    let instance = linker.instantiate_and_start(&mut store, module).map_err(|e| classify_error(e, store.data(), limits))?;
    let memory =
        instance.get_memory(&store, EXPORT_MEMORY).ok_or_else(|| PluginError::InvalidModule(format!("missing required export `{EXPORT_MEMORY}`")))?;
    let run_fn = instance
        .get_typed_func::<(u32, u32, u32, u32), u64>(&store, EXPORT_RUN)
        .map_err(|_| PluginError::InvalidModule(format!("missing required export `{EXPORT_RUN}`")))?;

    let params_json = serde_json::to_vec(params).map_err(|e| PluginError::InvalidGuestBuffer(e.to_string()))?;
    if params_json.len() > MAX_PAYLOAD_BYTES {
        return Err(PluginError::InvalidGuestBuffer("params payload exceeds limit".into()));
    }
    let (cmd_ptr, cmd_len) = write_guest_buf(&instance, &memory, &mut store, command.as_bytes(), limits)?;
    let (p_ptr, p_len) = write_guest_buf(&instance, &memory, &mut store, &params_json, limits)?;
    let packed = run_fn.call(&mut store, (cmd_ptr, cmd_len, p_ptr, p_len)).map_err(|e| classify_error(e, store.data(), limits))?;
    free_guest_buf(&instance, &mut store, cmd_ptr, cmd_len);
    free_guest_buf(&instance, &mut store, p_ptr, p_len);

    if packed == 0 {
        return Ok(Value::Null);
    }
    let (res_ptr, res_len) = unpack_ptr_len(packed);
    let raw = read_guest_str(&memory, &store, res_ptr, res_len, MAX_PAYLOAD_BYTES)?;
    free_guest_buf(&instance, &mut store, res_ptr, res_len);
    if raw.trim().is_empty() {
        return Ok(Value::Null);
    }
    match serde_json::from_str::<RunEnvelope>(&raw) {
        Ok(RunEnvelope::Ok { ok }) => Ok(ok),
        Ok(RunEnvelope::Err { err }) => Err(PluginError::GuestError(err)),
        Err(e) => Err(PluginError::InvalidGuestBuffer(format!("invalid run response JSON: {e}"))),
    }
}
