//! Starting Chromium: the browser process and the helper entry, and the wake-up hook that lets
//! Chromium ask the interface loop for a turn.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use cef::*;

use crate::scheme::{FactoryBuilder, SCHEME};

type Wake = Box<dyn Fn(Option<Duration>) + Send + Sync>;
static WAKE: OnceLock<Wake> = OnceLock::new();

/// Where Chromium asks for a turn: `None` means as soon as possible, `Some(d)` after `d`. The
/// interface wires this to its repaint request once its window exists.
pub fn set_wake(f: impl Fn(Option<Duration>) + Send + Sync + 'static) {
    let _ = WAKE.set(Box::new(f));
}

pub(crate) fn wake(after: Option<Duration>) {
    if let Some(w) = WAKE.get() {
        w(after);
    }
}

#[derive(Clone)]
struct LysApp;

wrap_app! {
    struct LysAppBuilder {
        app: LysApp,
    }

    impl App {
        fn on_register_custom_schemes(&self, registrar: Option<&mut SchemeRegistrar>) {
            let Some(registrar) = registrar else { return };
            use cef::sys::cef_scheme_options_t as O;
            let opts = O::CEF_SCHEME_OPTION_STANDARD as i32
                | O::CEF_SCHEME_OPTION_SECURE as i32
                | O::CEF_SCHEME_OPTION_CORS_ENABLED as i32
                | O::CEF_SCHEME_OPTION_FETCH_ENABLED as i32;
            registrar.add_custom_scheme(Some(&SCHEME.into()), opts);
        }

        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefStringUtf16>,
            command_line: Option<&mut CommandLine>,
        ) {
            let Some(cl) = command_line else { return };
            cl.append_switch(Some(&"use-mock-keychain".into()));
            cl.append_switch(Some(&"noerrdialogs".into()));
            cl.append_switch(Some(&"hide-crash-restore-bubble".into()));
            // On a fresh Linux profile the browser's first-run flow stops embedded CEF with exit code 28.
            #[cfg(target_os = "linux")]
            cl.append_switch(Some(&"no-first-run".into()));
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(PumpBuilder::new(Pump))
        }
    }
}

#[derive(Clone)]
struct Pump;

wrap_browser_process_handler! {
    struct PumpBuilder {
        p: Pump,
    }

    impl BrowserProcessHandler {
        fn on_schedule_message_pump_work(&self, delay_ms: i64) {
            let after = u64::try_from(delay_ms).ok().filter(|&ms| ms > 0).map(Duration::from_millis);
            wake(after);
        }
    }
}

fn app() -> App {
    LysAppBuilder::new(LysApp)
}

/// What starting the program found out.
pub enum Boot {
    /// This process is a Chromium helper that has finished its work: exit with this code.
    Subprocess(i32),
    /// This is the browser process; Chromium is initialised.
    Browser(Runtime),
    /// Chromium could not start.
    Failed(String),
}

/// Holds Chromium open; shut down on drop, after every page is closed.
pub struct Runtime {
    _private: (),
}

impl Drop for Runtime {
    fn drop(&mut self) {
        shutdown();
    }
}

/// Call first in `main`, before any window exists. `cache_dir` is where Chromium keeps its
/// profile folder (a temporary place is fine: no deck data is stored there).
pub fn boot(cache_dir: PathBuf) -> Boot {
    #[cfg(target_os = "macos")]
    let _loader = {
        let exe = match std::env::current_exe() {
            Ok(e) => e,
            Err(e) => return Boot::Failed(format!("cannot find this program: {e}")),
        };
        let loader = library_loader::LibraryLoader::new(&exe, false);
        if !loader.load() {
            return Boot::Failed("could not load the Chromium Embedded Framework".into());
        }
        loader
    };
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = args::Args::new();
    let mut app = app();
    let ret = execute_process(Some(args.as_main_args()), Some(&mut app), std::ptr::null_mut());
    if ret >= 0 {
        return Boot::Subprocess(ret);
    }
    let settings = Settings {
        windowless_rendering_enabled: 1,
        external_message_pump: 1,
        root_cache_path: cache_dir.to_string_lossy().as_ref().into(),
        // Chromium's own sandbox needs a setuid helper on Linux and a separate starter program
        // on Windows, neither of which an unpacked build has; the page is the deck's own
        // content, not the web.
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        no_sandbox: 1,
        ..Default::default()
    };
    if initialize(Some(args.as_main_args()), Some(&settings), Some(&mut app), std::ptr::null_mut()) != 1 {
        return Boot::Failed("Chromium did not initialise".into());
    }
    let mut factory = FactoryBuilder::build();
    if register_scheme_handler_factory(Some(&SCHEME.into()), None, Some(&mut factory)) != 1 {
        return Boot::Failed("the lys scheme could not be registered".into());
    }
    // The library loader must outlive Chromium; leak it for the life of the process.
    #[cfg(target_os = "macos")]
    std::mem::forget(_loader);
    Boot::Browser(Runtime { _private: () })
}

/// The helper executable's whole body: run the sub-process Chromium asked for.
pub fn run_helper() {
    let args = args::Args::new();

    #[cfg(target_os = "macos")]
    let _sandbox = {
        let mut sandbox = sandbox::Sandbox::new();
        sandbox.initialize(args.as_main_args());
        sandbox
    };

    #[cfg(target_os = "macos")]
    let _loader = match std::env::current_exe() {
        Ok(exe) => {
            let loader = library_loader::LibraryLoader::new(&exe, true);
            if !loader.load() {
                return;
            }
            loader
        }
        Err(_) => return,
    };

    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let mut app = app();
    execute_process(Some(args.as_main_args()), Some(&mut app), std::ptr::null_mut());
}
