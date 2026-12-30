//! The extensions' Objective-C side: a `QLThumbnailProvider` subclass ([`thumbnail`]), an
//! `NSViewController` for the Space bar ([`preview`]) and the executables' entry point ([`run`]).
//!
//! Defining Objective-C classes and calling Quick Look's completion blocks needs `unsafe`, hence
//! this module's allowance. The drawing is read and drawn in [`crate::picture`], under [`guarded`],
//! so a bug there becomes an error for Quick Look rather than a panic unwinding into Objective-C.
//!
//! Adapted from VectorCraft's extensions (storytold/vectorcraft `apps/vectorcraft-ql`).
#![allow(unsafe_code)]

mod preview;
mod thumbnail;

use std::ffi::{CString, c_char, c_int};
use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;
use std::process::ExitCode;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread as _, ClassType as _};
use objc2_foundation::{NSDictionary, NSError, NSErrorUserInfoKey, NSLocalizedDescriptionKey, NSString, NSURL};

use crate::picture::{PictureError, Result};

/// Which extension an executable is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extension {
    Thumbnail,
    Preview,
}

#[link(name = "Foundation", kind = "framework")]
// SAFETY: Foundation exports NSExtensionMain with this C signature.
unsafe extern "C" {
    /// The entry point of app extensions: makes the bundle's `NSExtensionPrincipalClass` and serves
    /// Quick Look's requests. It doesn't return while the extension runs.
    fn NSExtensionMain(argc: c_int, argv: *mut *mut c_char) -> c_int;
}

/// The extension executable's `main`.
pub fn run(which: Extension) -> ExitCode {
    // The DWG reader wants a process of its own, so a hostile file can't take the app down with it.
    // This is one: sandboxed, started by Quick Look, and holding nobody's work.
    cadcraft_io::dwg_worker::allow_in_process();
    // Registers the class with the Objective-C runtime, where NSExtensionMain looks it up by name.
    let _ = match which {
        Extension::Thumbnail => thumbnail::ThumbnailProvider::class(),
        Extension::Preview => preview::PreviewController::class(),
    };
    let mut args: Vec<Vec<u8>> = std::env::args_os().filter_map(|arg| CString::new(arg.into_vec()).ok().map(CString::into_bytes_with_nul)).collect();
    let mut argv: Vec<*mut c_char> = args.iter_mut().map(|arg| arg.as_mut_ptr().cast()).collect();
    argv.push(std::ptr::null_mut());
    let argc = c_int::try_from(args.len()).unwrap_or(0);
    // SAFETY: argv holds `argc` NUL-terminated strings, then a null pointer, as C's `main` gets
    // them; `args` outlives the call.
    let code = unsafe { NSExtensionMain(argc, argv.as_mut_ptr()) };
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// `f`, with a panic (a bug) turned into an error.
fn guarded<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(Err(PictureError::System("internal preview error")))
}

/// The `NSError` Quick Look gets for `e`.
fn ns_error(e: &PictureError) -> Retained<NSError> {
    let message: Retained<AnyObject> = Retained::into_super(Retained::into_super(NSString::from_str(&e.to_string())));
    // SAFETY: NSLocalizedDescriptionKey is a constant NSString Foundation exports.
    let key: &NSErrorUserInfoKey = unsafe { NSLocalizedDescriptionKey };
    let info = NSDictionary::<NSErrorUserInfoKey, AnyObject>::from_retained_objects(&[key], &[message]);
    let domain = NSString::from_str("ai.storyteller.cadcraft.quicklook");
    // SAFETY: the user info maps an NSString key to an NSString, as NSError expects.
    unsafe { NSError::initWithDomain_code_userInfo(NSError::alloc(), &domain, 1, Some(&info)) }
}

/// The path of a `file:` URL.
fn file_path(url: &NSURL) -> Result<PathBuf> {
    url.to_file_path().ok_or(PictureError::System("the request has no file path"))
}
