//! Lythos desktop application entry point: CLI dispatch, CEF bootstrap, and `eframe` window shell.
//!
//! # Modes of Operation
//!
//! - `lythos [deck.lys]`: boots Chromium via `lythos_stage::boot`, opens the `eframe`/`wgpu`
//!   window, connects OS [`Services`], and runs [`Shell`] (`impl eframe::App`).
//! - `lythos export|import|mcp ...`: handled headlessly by [`cli`] before CEF initializes.
//! - `--features selftest` (`LYTHOS_SELFTEST=<dir>`): compiles in the live-CEF end-to-end test
//!   harness (excluded from default release binaries).
//!
//! # Safety Boundary
//!
//! Inherits workspace `unsafe_code = "forbid"`; all `unsafe` FFI lives in `lythos-platform` and
//! `lythos-stage`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

mod cli;
mod cli_mcp;
#[cfg(target_os = "macos")]
mod native_menu;
#[cfg(feature = "selftest")]
mod selftest;

use lythos_stage::{Boot, CefStage};
use lythos_ui::{LythosApp, Services};
use serde_json::json;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = cli::run(&args) {
        return std::process::ExitCode::from(u8::try_from(code).unwrap_or(1));
    }
    #[cfg(not(feature = "selftest"))]
    if std::env::var_os("LYTHOS_SELFTEST").is_some() {
        eprintln!("Lythos: LYTHOS_SELFTEST is set, but this binary was built without `--features selftest`.");
        return std::process::ExitCode::FAILURE;
    }
    // Custom cache folder lets parallel runs (such as self-tests) live beside an open app.
    lythos_platform::finder::install_early();
    let cache = std::env::var_os("LYTHOS_CACHE").map_or_else(|| std::env::temp_dir().join("lythos-chromium"), std::path::PathBuf::from);
    let runtime = match lythos_stage::boot(cache) {
        Boot::Subprocess(code) => return std::process::ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Boot::Failed(why) => {
            eprintln!("Lythos could not start its stage: {why}");
            return std::process::ExitCode::FAILURE;
        }
        Boot::Browser(rt) => rt,
    };

    let deck: Option<PathBuf> = std::env::args().skip(1).find(|a| !a.starts_with('-')).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Lythos")
            .with_icon(std::sync::Arc::new(app_icon()))
            .with_inner_size([1600.0, 1000.0])
            .with_min_inner_size([1100.0, 700.0]),
        ..Default::default()
    };
    let started = Instant::now();
    let mut runtime = Some(runtime);
    let result = eframe::run_native(
        "Lythos",
        options,
        Box::new(move |cc| {
            let runtime = runtime.take();
            if let Err(e) = lythos_ui::framework::install(&cc.egui_ctx, false) {
                eprintln!("{e}");
            }
            // Finder's "open this deck" arrives as a message to the application delegate.
            lythos_platform::finder::install();
            let ctx = cc.egui_ctx.clone();
            lythos_stage::set_wake(move |after| match after {
                Some(d) => ctx.request_repaint_after(d),
                // The browser wants its turn soon: within a frame at 60 Hz is soon enough, and it
                // keeps a 120 Hz display from drawing the window twice per page frame.
                None => ctx.request_repaint_after(Duration::from_millis(12)),
            });
            let services = Services {
                pick_picture: Some(Box::new(|| rfd::FileDialog::new().add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "webp"]).pick_file())),
                clipboard_image: Some(Box::new(clipboard_png)),
                cursor: Some(Box::new(cursor_position)),
                pick_open: Some(Box::new(|| rfd::FileDialog::new().add_filter("Lythos deck", &["lys"]).pick_file())),
                pick_font: Some(Box::new(|| rfd::FileDialog::new().add_filter("Fonts", &["woff2", "woff", "ttf", "otf"]).pick_file())),
                pick_save: Some(Box::new(|name| rfd::FileDialog::new().set_file_name(name).save_file())),
                pick_attachments: Some(Box::new(|| rfd::FileDialog::new().pick_files().unwrap_or_default())),
                pick_folder: Some(Box::new(|| rfd::FileDialog::new().pick_folder())),
                pick_import: Some(Box::new(|| rfd::FileDialog::new().add_filter("Slide deck", &["pdf", "pptx"]).pick_file())),
                render_pdf: Some(lythos_platform::pdf::render_pages),
            };
            let mut stage = CefStage::new();
            if let Some(rs) = &cc.wgpu_render_state {
                stage.share_frames(rs.device.clone(), rs.queue.clone());
            }
            let mut app = LythosApp::new(Box::new(stage), services);
            app.enable_recovery();
            app.load_chat_agent();
            app.session.recent = lythos_engine::recent::Recent::with_default_file();
            if let Some(p) = deck {
                app.run("file.open", json!({ "path": p }));
            }
            #[cfg(target_os = "macos")]
            let menu = native_menu::NativeMenu::new(cc.egui_ctx.clone());
            Ok(Box::new(Shell {
                #[cfg(target_os = "macos")]
                menu,
                perf: [false; 2],
                rate: (Instant::now(), 0, 0, 0.0),
                logic_ms: 0.0,
                title: String::new(),
                app,
                runtime,
                started,
                tagged: None,
                #[cfg(feature = "selftest")]
                selftest: std::env::var_os("LYTHOS_SELFTEST").map(|d| selftest::Run::new(PathBuf::from(d))),
            }))
        }),
    );
    if let Err(e) = result {
        eprintln!("Lythos: {e}");
    }
    std::process::ExitCode::SUCCESS
}

/// The app's icon for the Dock and window. eframe puts its own default icon over the bundle's
/// unless the app passes one.
fn app_icon() -> egui::IconData {
    let decoder = png::Decoder::new(std::io::Cursor::new(&include_bytes!("../../../assets/icon/lythos-512.png")[..]));
    let Ok(mut reader) = decoder.read_info() else { return egui::IconData::default() };
    let mut buf = vec![0; reader.output_buffer_size()];
    match reader.next_frame(&mut buf) {
        Ok(info) if info.color_type == png::ColorType::Rgba && info.bit_depth == png::BitDepth::Eight => {
            buf.truncate(info.buffer_size());
            egui::IconData { rgba: buf, width: info.width, height: info.height }
        }
        _ => egui::IconData::default(),
    }
}

/// The picture on the system clipboard, encoded as PNG.
#[cfg(target_os = "macos")]
fn cursor_position() -> Option<(f32, f32)> {
    use core_graphics::event::CGEvent;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
    let at = CGEvent::new(source).ok()?.location();
    Some((at.x as f32, at.y as f32))
}

#[cfg(not(target_os = "macos"))]
fn cursor_position() -> Option<(f32, f32)> {
    None
}

fn clipboard_png() -> Option<Vec<u8>> {
    let img = arboard::Clipboard::new().ok()?.get_image().ok()?;
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, u32::try_from(img.width).ok()?, u32::try_from(img.height).ok()?);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().ok()?.write_image_data(&img.bytes).ok()?;
    Some(out)
}

struct Shell {
    perf: [bool; 2],
    /// `LYTHOS_PERF`: window frames and stage paints counted over the last second.
    rate: (Instant, u32, u64, f64),
    logic_ms: f64,
    title: String,
    app: LythosApp,
    /// Chromium, shut down when the window closes.
    runtime: Option<lythos_stage::Runtime>,
    started: Instant,
    /// Frames since the window's colour space was last set (it is set again now and then).
    tagged: Option<u32>,
    #[cfg(feature = "selftest")]
    selftest: Option<selftest::Run>,
    #[cfg(target_os = "macos")]
    menu: native_menu::NativeMenu,
}

impl eframe::App for Shell {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        #[cfg(target_os = "macos")]
        self.menu.input(raw);
        #[cfg(not(target_os = "macos"))]
        let _ = raw;
        self.app.before_input(ctx);
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Decks Finder asked for (double-click, Open With, dropped on the Dock icon).
        for path in lythos_platform::finder::take() {
            self.app.open_path(&path);
        }
        #[cfg(target_os = "macos")]
        {
            self.menu.act(&mut self.app, ctx);
            self.menu.update(&self.app);
        }
        let t0 = Instant::now();
        self.app.logic(ctx);
        self.logic_ms += t0.elapsed().as_secs_f64() * 1000.0;
        // Only when it changes: a viewport command asks for another frame, so one every frame
        // makes the window draw as fast as it can, forever.
        let title = self.app.window_title();
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        // A safety net so the browser always gets a turn even if it missed asking for one.
        ctx.request_repaint_after(self.app.idle_repaint());
        #[cfg(feature = "selftest")]
        if let Some(run) = self.selftest.as_mut() {
            selftest::tick(&mut self.app, run, self.started.elapsed().as_secs_f32(), ctx);
        }
        self.app.close_path(ctx);
    }

    fn on_exit(&mut self) {
        self.app.shutdown_stage();
        // Shut Chromium down now, while the window still exists.
        drop(self.runtime.take());
        // macOS: end the process here. Letting eframe tear the window down sends
        // `applicationWillTerminate` while winit is still inside an event, which it treats as a
        // fatal re-entrancy.
        #[cfg(target_os = "macos")]
        std::process::exit(0);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if std::env::var_os("LYTHOS_PERF").is_some() {
            if !self.perf[0] {
                self.perf[0] = true;
                eprintln!("[perf] first window frame {:.2} s after start", self.started.elapsed().as_secs_f32());
            }
            if !self.perf[1] && self.app.has_stage_frame() {
                self.perf[1] = true;
                eprintln!("[perf] first stage frame {:.2} s after start", self.started.elapsed().as_secs_f32());
            }
        }
        // The layer exists after the first frame; tag it, and again now and then in case it is replaced.
        match self.tagged {
            Some(n) if n < 300 => self.tagged = Some(n + 1),
            _ => {
                use raw_window_handle::HasWindowHandle;
                self.tagged = frame.window_handle().is_ok_and(lythos_platform::tag_srgb).then_some(0);
                if std::env::var_os("LYTHOS_PERF").is_some() && self.tagged.is_some() {
                    eprintln!("[perf] window layer tagged sRGB at {:.2} s", self.started.elapsed().as_secs_f32());
                }
            }
        }
        lythos_ui::framework::before_ui(ui.ctx(), &*frame);
        let rs = frame.wgpu_render_state();
        let t0 = Instant::now();
        self.app.ui(ui, rs);
        if std::env::var_os("LYTHOS_PERF").is_some() {
            self.rate.1 += 1;
            self.rate.3 += t0.elapsed().as_secs_f64() * 1000.0;
            if self.rate.0.elapsed().as_secs_f32() >= 1.0 {
                let (gen_now, w, h) = self.app.stage_generation().unwrap_or((0, 0, 0));
                eprintln!(
                    "[perf] {:.0} window fps · {:.0} stage paints/s ({w}x{h}) · ui {:.1} ms + logic {:.1} ms per frame",
                    self.rate.1 as f32 / self.rate.0.elapsed().as_secs_f32(),
                    (gen_now - self.rate.2) as f32 / self.rate.0.elapsed().as_secs_f32(),
                    self.rate.3 / f64::from(self.rate.1.max(1)),
                    self.logic_ms / f64::from(self.rate.1.max(1))
                );
                self.logic_ms = 0.0;
                self.rate = (Instant::now(), 0, gen_now, 0.0);
            }
        }
    }
}
