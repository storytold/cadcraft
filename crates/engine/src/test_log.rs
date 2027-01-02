//! One logger for every test in this crate. The logger is process-global, so two tests that each
//! installed their own would fight over it. Records go to the buffer of the thread that logged
//! them, so each test collects only its own, however many run in the same process.
#![allow(clippy::unwrap_used)]

use std::cell::RefCell;
use std::sync::Once;

thread_local! {
    static RECORDS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        let _ = RECORDS.try_with(|r| r.borrow_mut().push(record.args().to_string()));
    }
    fn flush(&self) {}
}

static CAPTURE: Capture = Capture;
static INSTALL: Once = Once::new();

/// Runs `f` and returns the messages it logged (warnings and above) on this thread.
pub fn capture(f: impl FnOnce()) -> Vec<String> {
    INSTALL.call_once(|| {
        log::set_logger(&CAPTURE).expect("the test logger must be the only logger in the test process");
        log::set_max_level(log::LevelFilter::Warn);
    });
    RECORDS.with(|r| r.borrow_mut().clear());
    f();
    RECORDS.with(|r| std::mem::take(&mut *r.borrow_mut()))
}
