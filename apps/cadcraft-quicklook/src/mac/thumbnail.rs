//! The thumbnail extension's principal class. A drawing it can't show is an error, for which Finder
//! keeps the document icon.

use std::ptr::NonNull;

use block2::{DynBlock, RcBlock};
use objc2::define_class;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject};
use objc2_core_foundation::{CFData, CFRetained, CGSize};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGContext, CGDataProvider, CGImage, CGImageAlphaInfo, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSError, NSObjectProtocol};
use objc2_quick_look_thumbnailing::{QLFileThumbnailRequest, QLThumbnailProvider, QLThumbnailReply};

use super::{file_path, guarded, ns_error};
use crate::picture::{Picture, PictureError, Result, thumbnail};

define_class!(
    /// `NSExtensionPrincipalClass` of `CADCraftThumbnail.appex`.
    // SAFETY: the listed class and ancestor match the framework's hierarchy.
    #[unsafe(super(QLThumbnailProvider, NSObject))]
    #[name = "CADCraftThumbnailProvider"]
    pub(super) struct ThumbnailProvider;

    // SAFETY: the provider inherits NSObjectProtocol from its superclass.
    unsafe impl NSObjectProtocol for ThumbnailProvider {}

    impl ThumbnailProvider {
        // SAFETY: the signature is the one Quick Look declares for this selector.
        #[unsafe(method(provideThumbnailForFileRequest:completionHandler:))]
        fn provide_thumbnail(&self, request: &QLFileThumbnailRequest, handler: &DynBlock<dyn Fn(*mut QLThumbnailReply, *mut NSError)>) {
            match guarded(|| reply(request)) {
                Ok(reply) => handler.call((Retained::as_ptr(&reply).cast_mut(), std::ptr::null_mut())),
                Err(e) => handler.call((std::ptr::null_mut(), Retained::as_ptr(&ns_error(&e)).cast_mut())),
            }
        }
    }
);

fn reply(request: &QLFileThumbnailRequest) -> Result<Retained<QLThumbnailReply>> {
    // SAFETY: plain property reads.
    let (url, max, scale) = unsafe { (request.fileURL(), request.maximumSize(), request.scale()) };
    // Points to pixels: 2 on Retina screens.
    let scale = if scale.is_finite() { scale.clamp(1.0, 4.0) } else { 1.0 };
    let picture = thumbnail(&file_path(&url)?, (max.width * scale, max.height * scale))?;
    let image = cg_image(&picture).ok_or(PictureError::System("unable to create the thumbnail image"))?;
    let size = CGSize::new(f64::from(picture.width) / scale, f64::from(picture.height) / scale);
    let draw = RcBlock::new(move |cx: NonNull<CGContext>| -> Bool {
        // SAFETY: Quick Look passes the bitmap context it takes the thumbnail from.
        let cx = unsafe { cx.as_ref() };
        CGContext::draw_image(Some(cx), CGContext::clip_bounding_box(Some(cx)), Some(&image));
        Bool::YES
    });
    // SAFETY: the block owns the image it draws, for as long as Quick Look keeps the block.
    Ok(unsafe { QLThumbnailReply::replyWithContextSize_drawingBlock(size, &draw) })
}

/// `p` as an sRGB Core Graphics image.
pub(super) fn cg_image(p: &Picture) -> Option<CFRetained<CGImage>> {
    let (w, h) = (usize::try_from(p.width).ok()?, usize::try_from(p.height).ok()?);
    if p.rgba.len() != w.checked_mul(h)?.checked_mul(4)? {
        return None;
    }
    let provider = CGDataProvider::with_cf_data(Some(&CFData::from_bytes(&p.rgba)))?;
    // SAFETY: kCGColorSpaceSRGB is a constant CFString Core Graphics exports.
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let info = CGBitmapInfo(CGImageAlphaInfo::NoneSkipLast.0);
    let intent = CGColorRenderingIntent::RenderingIntentDefault;
    // SAFETY: the provider holds w × h pixels of 4 bytes in rows of w × 4 bytes; no decode array.
    unsafe { CGImage::new(w, h, 8, 32, w * 4, Some(&space), info, Some(&provider), std::ptr::null(), true, intent) }
}
