//! The user's command aliases (ALIASEDIT, REINIT). The alias store is process-wide: a test that
//! loads `L, *PLINE` or makes ΛΙΝΕ an alias of CIRCLE changes what every other test in the same
//! process types. So these tests keep a binary of their own, away from `tests/it`, and all take
//! one lock.

use std::sync::Mutex;

#[path = "../support/temp_dir.rs"]
mod temp_dir;

mod alias_file;
mod alias_prefix;
mod greek_keyboard_aliases;
mod lisp_over_alias;

/// Held by every test here while it changes the aliases.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
