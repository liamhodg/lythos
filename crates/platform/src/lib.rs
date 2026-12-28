//! Platform integration. Unsafe code is limited to documented macOS FFI calls.
pub mod finder;
pub mod pdf;

use raw_window_handle::WindowHandle;

/// Tag the window's Metal layer as sRGB. True when a layer was found and tagged (or there is
/// nothing to tag on this platform).
#[cfg(target_os = "macos")]
pub fn tag_srgb(handle: WindowHandle<'_>) -> bool {
    use objc2::rc::Retained;
    use objc2_app_kit::NSView;
    use objc2_core_graphics::{CGColorSpace, kCGColorSpaceSRGB};
    use objc2_quartz_core::{CALayer, CAMetalLayer};

    let raw_window_handle::RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return false;
    };
    #[allow(unsafe_code)]
    // SAFETY: the handle is the window's content view, which outlives this call; both calls only
    // read it or set a property on its layer, on the thread that owns the window.
    let (view, space) =
        unsafe { (h.ns_view.cast::<NSView>().as_ref(), CGColorSpace::with_name(Some(kCGColorSpaceSRGB))) };
    let Some(space) = space else { return false };
    let mut found = false;
    let mut tag = |layer: &Retained<CALayer>| {
        if let Some(metal) = layer.downcast_ref::<CAMetalLayer>() {
            metal.setColorspace(Some(&space));
            found = true;
        }
    };
    if let Some(layer) = view.layer() {
        tag(&layer);
        #[allow(unsafe_code)]
        // SAFETY: as above.
        if let Some(subs) = unsafe { layer.sublayers() } {
            for i in 0..subs.count() {
                tag(&subs.objectAtIndex(i));
            }
        }
    }
    found
}

#[cfg(not(target_os = "macos"))]
pub fn tag_srgb(_handle: WindowHandle<'_>) -> bool {
    true
}
