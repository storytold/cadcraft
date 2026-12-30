//! The preview extension's principal class: it answers the Space bar with a view of the drawing that
//! can be zoomed into and has a menu of its spaces, as the app's tabs, or, for a file too large to
//! draw, a line of text that says so.
//!
//! Reading and drawing can take seconds, so they run on a thread of their own; the view is only
//! touched on the main thread.

use std::cell::RefCell;
use std::sync::Arc;

use block2::DynBlock;
use dispatch2::{DispatchQueue, MainThreadBound};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility as _, NSAutoresizingMaskOptions, NSColor, NSImage, NSImageScaling, NSImageView, NSPopUpButton, NSScrollView, NSTextAlignment,
    NSTextField, NSView, NSViewController,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSError, NSObjectProtocol, NSString, NSURL};
use objc2_quick_look_ui::QLPreviewingController;

use super::thumbnail::cg_image;
use super::{file_path, guarded, ns_error};
use crate::picture::{Picture, PictureError, Preview, Result};

/// The size the view is made at, in points; Quick Look then sizes it.
const SIZE: CGSize = CGSize { width: 960.0, height: 680.0 };
/// The height of the strip that holds the menu.
const STRIP: CGFloat = 40.0;
/// How far the picture can be zoomed: past its own pixels, there is nothing more to see.
const MAX_ZOOM: CGFloat = 12.0;

/// The parts of the view that change.
pub(super) struct Parts {
    scroll: Retained<NSScrollView>,
    image: Retained<NSImageView>,
    message: Retained<NSTextField>,
    menu: Retained<NSPopUpButton>,
    preview: Option<Arc<Preview>>,
}

define_class!(
    /// `NSExtensionPrincipalClass` of `CADCraftPreview.appex`.
    // SAFETY: NSViewController may be subclassed, and the class has no Drop.
    #[unsafe(super(NSViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "CADCraftPreviewController"]
    #[ivars = RefCell<Option<Parts>>]
    pub(super) struct PreviewController;

    // SAFETY: the controller inherits NSObjectProtocol from its superclass.
    unsafe impl NSObjectProtocol for PreviewController {}

    // SAFETY: the methods override or implement selectors with the signatures AppKit declares.
    impl PreviewController {
        // SAFETY: NSViewController's designated initializer, which Quick Look calls through `init`.
        #[unsafe(method_id(initWithNibName:bundle:))]
        fn init_with_nib(this: objc2::rc::Allocated<Self>, _nib: Option<&AnyObject>, _bundle: Option<&AnyObject>) -> Retained<Self> {
            let this = this.set_ivars(RefCell::new(None));
            let none: Option<&AnyObject> = None;
            // SAFETY: the superclass's designated initializer; there is no nib.
            unsafe { msg_send![super(this), initWithNibName: none, bundle: none] }
        }

        // SAFETY: the signature AppKit declares.
        #[unsafe(method(loadView))]
        fn load_view(&self) {
            self.build();
        }

        // SAFETY: a target-action method: one object argument, no result.
        #[unsafe(method(choose:))]
        fn choose(&self, menu: &NSPopUpButton) {
            if let Ok(index) = usize::try_from(menu.indexOfSelectedItem()) {
                self.draw(index);
            }
        }
    }

    // SAFETY: the method implements the selector and signature Quick Look declares.
    unsafe impl QLPreviewingController for PreviewController {
        // SAFETY: the signature is the one Quick Look declares for this selector.
        #[unsafe(method(preparePreviewOfFileAtURL:completionHandler:))]
        fn prepare(&self, url: &NSURL, handler: &DynBlock<dyn Fn(*mut NSError)>) {
            let path = file_path(url);
            let handler = handler.copy();
            self.work(
                move || {
                    let preview = Preview::open(&path?)?;
                    let picture = preview.draw(preview.first);
                    Ok((preview, picture))
                },
                handler,
                |this, opened, handler| {
                    let error = match opened {
                        Ok((preview, picture)) => {
                            this.fill_menu(preview);
                            this.show(picture);
                            None
                        }
                        // As an error, Quick Look would show the icon and no reason.
                        Err(e @ PictureError::TooLarge(_)) => {
                            this.show(Err(e));
                            None
                        }
                        Err(e) => Some(ns_error(&e)),
                    };
                    handler.call((error.as_ref().map_or(std::ptr::null_mut(), |e| Retained::as_ptr(e).cast_mut()),));
                },
            );
        }
    }
);

impl PreviewController {
    /// `f` on a thread of its own, then `done` with its result and `kept` on the main thread.
    fn work<T: Send + 'static, K: 'static>(
        &self,
        f: impl FnOnce() -> Result<T> + Send + 'static,
        kept: K,
        done: impl FnOnce(&Self, Result<T>, K) + Send + 'static,
    ) {
        let main = MainThreadBound::new((self.retain(), kept), self.mtm());
        std::thread::spawn(move || {
            let result = guarded(f);
            DispatchQueue::main().exec_async(move || {
                if let Some(mtm) = MainThreadMarker::new() {
                    let (this, kept) = main.into_inner(mtm);
                    done(&this, result, kept);
                }
            });
        });
    }

    fn build(&self) {
        let mtm = self.mtm();
        let whole = CGRect::new(CGPoint::ZERO, SIZE);
        let fills = NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
        let root = NSView::initWithFrame(NSView::alloc(mtm), whole);

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), whole);
        scroll.setAutoresizingMask(fills);
        scroll.setHasHorizontalScroller(true);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setAllowsMagnification(true);
        scroll.setMaxMagnification(MAX_ZOOM);
        scroll.setMinMagnification(1.0);
        let image = NSImageView::initWithFrame(NSImageView::alloc(mtm), whole);
        image.setAutoresizingMask(fills);
        image.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        scroll.setDocumentView(Some(&image));
        root.addSubview(&scroll);

        let message = NSTextField::wrappingLabelWithString(&NSString::new(), mtm);
        message.setFrame(CGRect::new(CGPoint::new(40.0, SIZE.height / 2.0 - 30.0), CGSize::new(SIZE.width - 80.0, 60.0)));
        message.setAlignment(NSTextAlignment::Center);
        message.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin | NSAutoresizingMaskOptions::ViewMaxYMargin,
        );
        root.addSubview(&message);

        let frame = CGRect::new(CGPoint::new(10.0, SIZE.height - STRIP + 7.0), CGSize::new(320.0, 26.0));
        let menu = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), frame, false);
        menu.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
        menu.setAccessibilityLabel(Some(&NSString::from_str("Model or layout")));
        menu.setHidden(true);
        // SAFETY: the controller, which owns the menu's view, implements `choose:`.
        unsafe {
            menu.setTarget(Some(self));
            menu.setAction(Some(sel!(choose:)));
        }
        root.addSubview(&menu);

        self.setView(&root);
        self.setPreferredContentSize(SIZE);
        *self.ivars().borrow_mut() = Some(Parts { scroll, image, message, menu, preview: None });
    }

    /// The menu of `preview`'s spaces, in a strip above the picture; without a layout, there is
    /// nothing to choose and no strip.
    fn fill_menu(&self, preview: Preview) {
        let _ = self.view();
        let mut parts = self.ivars().borrow_mut();
        let Some(parts) = parts.as_mut() else { return };
        let names: Vec<_> = preview.names().map(NSString::from_str).collect();
        if names.len() > 1 {
            // Names are unique: AppKit drops an earlier item of the same name, and a drawing has none.
            for name in &names {
                parts.menu.addItemWithTitle(name);
            }
            parts.menu.selectItemAtIndex(isize::try_from(preview.first).unwrap_or(0));
            parts.menu.setHidden(false);
            let size = self.view().frame().size;
            parts.scroll.setFrameSize(CGSize::new(size.width, (size.height - STRIP).max(1.0)));
        }
        parts.preview = Some(Arc::new(preview));
    }

    /// Draw the space at `index` and show it, unless another has been chosen meanwhile.
    fn draw(&self, index: usize) {
        let Some(preview) = self.ivars().borrow().as_ref().and_then(|p| p.preview.clone()) else { return };
        self.work(
            move || preview.draw(index),
            index,
            |this, picture, index| {
                let chosen = this.ivars().borrow().as_ref().map(|p| p.menu.indexOfSelectedItem());
                if chosen.is_some_and(|c| usize::try_from(c) == Ok(index)) {
                    this.show(picture);
                }
            },
        );
    }

    /// The picture, whole, or why there is none.
    fn show(&self, picture: Result<Picture>) {
        let _ = self.view();
        let parts = self.ivars().borrow();
        let Some(parts) = parts.as_ref() else { return };
        let shown = picture.and_then(|p| {
            let image = cg_image(&p).ok_or(PictureError::System("unable to create the preview image"))?;
            let size = CGSize::new(p.width.into(), p.height.into());
            Ok((NSImage::initWithCGImage_size(NSImage::alloc(), &image, size), p.background))
        });
        parts.scroll.setMagnification(1.0);
        match shown {
            Ok((image, rgb)) => {
                let [r, g, b] = rgb.map(|c| CGFloat::from(c) / 255.0);
                parts.scroll.setBackgroundColor(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0));
                parts.image.setImage(Some(&image));
                parts.message.setStringValue(&NSString::new());
            }
            Err(e) => {
                parts.scroll.setBackgroundColor(&NSColor::windowBackgroundColor());
                parts.image.setImage(None);
                parts.message.setStringValue(&NSString::from_str(&e.to_string()));
            }
        }
    }
}
