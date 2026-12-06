//! The command alias store is process-wide (ALIASEDIT, REINIT): every test that changes it, or
//! that depends on the aliases another test leaves, holds this one lock. The tests of this binary
//! run in parallel, so a lock inside one module would not keep another module's aliases out.
//!
//! Shared by the integration tests (`#[path]`).

use std::sync::{Mutex, MutexGuard};

static ALIASES: Mutex<()> = Mutex::new(());

/// Hold while a test changes the process-wide aliases, or reads them as they are. A test that
/// panics poisons the lock; the next test takes it anyway, since each test clears the aliases it
/// used.
pub fn alias_lock() -> MutexGuard<'static, ()> {
    ALIASES.lock().unwrap_or_else(|e| e.into_inner())
}
