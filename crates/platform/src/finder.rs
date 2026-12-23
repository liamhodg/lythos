//! Opening a deck from Finder.
//!
//! macOS hands a double-clicked document to the running (or starting) application as an
//! `application:openURLs:` message to its delegate. The window library (winit) owns the delegate
//! and does not pass that message on, so this adds the method to the delegate's class. The paths
//! it receives wait in a list the app empties once a frame ([`take`]).

use std::path::PathBuf;
use std::sync::Mutex;

static WAITING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The decks Finder asked to open since the last call.
pub fn take() -> Vec<PathBuf> {
    WAITING.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default()
}

#[cfg(not(target_os = "macos"))]
pub fn install() {}
#[cfg(not(target_os = "macos"))]
pub fn install_early() {}

#[cfg(target_os = "macos")]
pub use mac::{install, install_early};

#[cfg(target_os = "macos")]
mod mac {
    use super::WAITING;
    use objc2::ffi;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{msg_send, sel};
    use std::path::PathBuf;

    /// What AppKit calls with the documents to open.
    #[allow(unsafe_code)]
    unsafe extern "C-unwind" fn open_urls(_this: *mut AnyObject, _cmd: Sel, _app: *mut AnyObject, urls: *mut AnyObject) {
        if urls.is_null() {
            return;
        }
        // SAFETY: AppKit passes an NSArray of NSURL; `count`, `objectAtIndex:` and `path` are
        // their documented messages, and every object lives until this method returns.
        unsafe {
            let count: usize = msg_send![urls, count];
            for i in 0..count {
                let url: *mut AnyObject = msg_send![urls, objectAtIndex: i];
                if url.is_null() {
                    continue;
                }
                let path: *mut AnyObject = msg_send![url, path];
                if path.is_null() {
                    continue;
                }
                let utf8: *const std::os::raw::c_char = msg_send![path, UTF8String];
                if utf8.is_null() {
                    continue;
                }
                let s = std::ffi::CStr::from_ptr(utf8).to_string_lossy().into_owned();
                if let Ok(mut w) = WAITING.lock() {
                    w.push(PathBuf::from(s));
                }
            }
        }
    }

    /// Add (or replace) `application:openURLs:` on `class`.
    #[allow(unsafe_code)]
    fn add_to_class(class: *const AnyClass) {
        // SAFETY: `class` is a registered class; the method added has the signature the type
        // string "v@:@@" describes (void, self, _cmd, two objects), and class_addMethod and
        // method_setImplementation may be called from any thread.
        unsafe {
            let imp: Imp = std::mem::transmute(open_urls as unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject));
            let sel = sel!(application:openURLs:);
            if !ffi::class_addMethod(class as *mut _, sel, imp, c"v@:@@".as_ptr()).as_bool() {
                let m = ffi::class_getInstanceMethod(class, sel);
                if !m.is_null() {
                    ffi::method_setImplementation(m, imp);
                }
            }
        }
    }

    /// Start looking for the window library's delegate class on another thread: a deck opened
    /// from Finder while the app is still starting is delivered before the window exists, so the
    /// method has to be there as soon as the class is.
    pub fn install_early() {
        std::thread::spawn(|| {
            for _ in 0..5000 {
                if let Some(class) = AnyClass::get(c"WinitApplicationDelegate") {
                    add_to_class(class);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_micros(500));
            }
        });
    }

    #[allow(unsafe_code)]
    pub fn install() {
        // SAFETY: `NSApplication` and `delegate` are plain AppKit messages sent from the main
        // thread; the class is the delegate's own.
        unsafe {
            let Some(app_class) = AnyClass::get(c"NSApplication") else { return };
            let app: *mut AnyObject = msg_send![app_class, sharedApplication];
            if app.is_null() {
                return;
            }
            let delegate: *mut AnyObject = msg_send![app, delegate];
            if delegate.is_null() {
                return;
            }
            let class: *const AnyClass = msg_send![delegate, class];
            add_to_class(class);
        }
    }
}
