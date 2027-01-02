//! The preview extension's principal class: it answers the Space bar with the drawing as a PNG, or,
//! for a file too large to draw, with a line of text that says so.

use std::ptr::NonNull;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{AnyThread as _, define_class};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSData, NSError, NSObjectProtocol};
use objc2_quick_look_ui::{QLFilePreviewRequest, QLPreviewProvider, QLPreviewReply, QLPreviewingController};
use objc2_uniform_type_identifiers::{UTTypePNG, UTTypeUTF8PlainText};

use super::{file_path, guarded, ns_error};
use crate::picture::{PictureError, Result, preview};

define_class!(
    /// `NSExtensionPrincipalClass` of `CADCraftPreview.appex`.
    // SAFETY: the listed class and ancestor match the framework's hierarchy.
    #[unsafe(super(QLPreviewProvider, NSObject))]
    #[name = "CADCraftPreviewProvider"]
    pub(super) struct PreviewProvider;

    // SAFETY: the provider inherits NSObjectProtocol from its superclass.
    unsafe impl NSObjectProtocol for PreviewProvider {}

    // SAFETY: the method implements the selector and signature Quick Look declares.
    unsafe impl QLPreviewingController for PreviewProvider {
        // SAFETY: the signature is the one Quick Look declares for this selector.
        #[unsafe(method(providePreviewForFileRequest:completionHandler:))]
        fn provide_preview(&self, request: &QLFilePreviewRequest, handler: &DynBlock<dyn Fn(*mut QLPreviewReply, *mut NSError)>) {
            match guarded(|| reply(request)) {
                Ok(reply) => handler.call((Retained::as_ptr(&reply).cast_mut(), std::ptr::null_mut())),
                Err(e) => handler.call((std::ptr::null_mut(), Retained::as_ptr(&ns_error(&e)).cast_mut())),
            }
        }
    }
);

fn reply(request: &QLFilePreviewRequest) -> Result<Retained<QLPreviewReply>> {
    // SAFETY: a plain property read.
    let url = unsafe { request.fileURL() };
    let (bytes, size) = match preview(&file_path(&url)?) {
        Ok((png, w, h)) => (png, Some(CGSize::new(w.into(), h.into()))),
        // As an error, Quick Look would show the icon and no reason.
        Err(e @ PictureError::TooLarge(_)) => (e.to_string().into_bytes(), None),
        Err(e) => return Err(e),
    };
    let data = NSData::with_bytes(&bytes);
    let make = RcBlock::new(move |_reply: NonNull<QLPreviewReply>, _error: *mut *mut NSError| -> *mut NSData {
        // Returned autoreleased, as a block's object result is.
        Retained::autorelease_return(data.clone())
    });
    // SAFETY: the types are constants the framework exports; the block returns valid data.
    Ok(unsafe {
        let kind = if size.is_some() { UTTypePNG } else { UTTypeUTF8PlainText };
        let size = size.unwrap_or(CGSize::new(480.0, 120.0));
        QLPreviewReply::initWithDataOfContentType_contentSize_dataCreationBlock(QLPreviewReply::alloc(), kind, size, &make)
    })
}
