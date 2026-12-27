//! Native desktop integration quarantine: Finder file-open hooks, PDF rasterization, and sRGB.
//!
//! # Safety Boundary
//!
//! This crate is one of only **two crates in the workspace permitted to call `unsafe` code**
//! (enforced via `unsafe_code = "deny"` here and in `lythos-stage`, vs. `unsafe_code = "forbid"`
//! across the other 8 crates). Every `#[allow(unsafe_code)]` block here is confined to documented
//! macOS AppKit / CoreGraphics calls:
//!
//! - [`finder`]: intercepts macOS Finder Open-With and Dock drop delegate events.
//! - [`pdf`]: renders PDF pages to PNG via CoreGraphics `CGPDFDocument` (macOS) or `pdftoppm`.
//! - [`tag_srgb`]: tags the window's `CAMetalLayer` as sRGB on macOS so WebGL colors match sRGB.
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

    let raw_window_handle::RawWindowHandle::AppKit(h) = handle.as_raw() else { return false };
    #[allow(unsafe_code)]
    // SAFETY: the handle is the window's content view, which outlives this call; both calls only
    // read it or set a property on its layer, on the thread that owns the window.
    let (view, space) = unsafe { (h.ns_view.cast::<NSView>().as_ref(), CGColorSpace::with_name(Some(kCGColorSpaceSRGB))) };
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
        let subs = unsafe { layer.sublayers() };
        if let Some(subs) = subs {
            for s in subs.iter() {
                tag(&s);
            }
        }
    }
    found
}

#[cfg(not(target_os = "macos"))]
pub fn tag_srgb(_handle: WindowHandle<'_>) -> bool {
    true
}
