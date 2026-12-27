//! Off-screen rendering: Chromium paints into a CPU buffer; this keeps the newest frame and the
//! rectangle that changed, for the interface to copy into its texture.

use std::sync::{Arc, Mutex};

use cef::*;

use crate::gpu::GpuFrame;

/// The newest frame: BGRA premultiplied, and the union of dirty rectangles not yet taken.
#[derive(Default)]
pub struct FrameBuf {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
    pub dirty: Option<[u32; 4]>,
    pub generation: u64,
}

/// Stage size in CSS pixels and the device scale factor.
pub type View = Arc<Mutex<(i32, i32, f32)>>;

#[derive(Clone)]
pub struct Osr {
    pub frame: Arc<Mutex<FrameBuf>>,
    pub view: View,
    /// Set for a page whose frames are received on the GPU; `frame` then holds only what was
    /// last read back.
    pub gpu: Option<Arc<Mutex<GpuFrame>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl FrameBuf {
    /// Merge a painted buffer into the frame, copying only the dirty rectangles when the size
    /// is unchanged.
    pub fn merge(&mut self, src: &[u8], w: u32, h: u32, rects: &[[u32; 4]]) {
        let len = (w as usize) * (h as usize) * 4;
        if src.len() < len {
            return;
        }
        if self.w != w || self.h != h || self.bgra.len() != len {
            self.w = w;
            self.h = h;
            self.bgra = src[..len].to_vec();
            self.dirty = Some([0, 0, w, h]);
        } else {
            let full = [[0, 0, w, h]];
            let rects = if rects.is_empty() { &full[..] } else { rects };
            let stride = (w as usize) * 4;
            for r in rects {
                let (x0, x1) = (r[0].min(w) as usize * 4, r[2].min(w) as usize * 4);
                for y in r[1].min(h)..r[3].min(h) {
                    let o = y as usize * stride;
                    self.bgra[o + x0..o + x1].copy_from_slice(&src[o + x0..o + x1]);
                }
                self.dirty = Some(match self.dirty {
                    None => *r,
                    Some(d) => [d[0].min(r[0]), d[1].min(r[1]), d[2].max(r[2]), d[3].max(r[3])],
                });
            }
        }
        self.generation += 1;
    }
}

wrap_render_handler! {
    pub struct OsrBuilder {
        o: Osr,
    }

    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(rect) = rect {
                let (w, h, _) = *lock(&self.o.view);
                rect.x = 0;
                rect.y = 0;
                rect.width = w.max(1);
                rect.height = h.max(1);
            }
        }

        fn screen_info(
            &self,
            _browser: Option<&mut Browser>,
            screen_info: Option<&mut ScreenInfo>,
        ) -> ::std::os::raw::c_int {
            let Some(si) = screen_info else { return 0 };
            si.device_scale_factor = lock(&self.o.view).2;
            1
        }

        fn on_paint(
            &self,
            _browser: Option<&mut Browser>,
            type_: PaintElementType,
            dirty_rects: Option<&[Rect]>,
            buffer: *const u8,
            width: ::std::os::raw::c_int,
            height: ::std::os::raw::c_int,
        ) {
            if type_ != PaintElementType::default() || width <= 0 || height <= 0 {
                return;
            }
            let rects: Vec<[u32; 4]> = dirty_rects
                .unwrap_or(&[])
                .iter()
                .map(|r| {
                    let cl = |v: i32, max: i32| u32::try_from(v.clamp(0, max)).unwrap_or(0);
                    [cl(r.x, width), cl(r.y, height), cl(r.x.saturating_add(r.width), width), cl(r.y.saturating_add(r.height), height)]
                })
                .collect();
            let (w, h) = (width as u32, height as u32);
            with_buffer(buffer, w, h, |src| lock(&self.o.frame).merge(src, w, h, &rects));
            crate::runtime::wake(None);
        }

        fn on_accelerated_paint(
            &self,
            _browser: Option<&mut Browser>,
            type_: PaintElementType,
            _dirty_rects: Option<&[Rect]>,
            info: Option<&AcceleratedPaintInfo>,
        ) {
            #[cfg(target_os = "macos")]
            if type_ == PaintElementType::default()
                && let (Some(info), Some(gpu)) = (info, self.o.gpu.as_ref())
            {
                let size = |w: i32, h: i32| (u32::try_from(w).unwrap_or(0), u32::try_from(h).unwrap_or(0));
                let coded = size(info.extra.coded_size.width, info.extra.coded_size.height);
                let shown = size(info.extra.content_rect.width, info.extra.content_rect.height);
                let shown = if shown.0 == 0 || shown.1 == 0 { coded } else { shown };
                crate::gpu::receive(&mut lock(gpu), info.shared_texture_io_surface, coded, shown);
                crate::runtime::wake(None);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (type_, info);
        }
    }
}

/// View the `w` × `h` BGRA buffer CEF passes to `on_paint` for the duration of `f`.
#[allow(unsafe_code)]
fn with_buffer(buffer: *const u8, w: u32, h: u32, f: impl FnOnce(&[u8])) {
    if buffer.is_null() {
        return;
    }
    let Some(len) = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)).filter(|&n| n <= isize::MAX as usize) else { return };
    // SAFETY: CEF documents `buffer` as a `w * h * 4` byte BGRA image valid until `on_paint`
    // returns, and `f` runs before this function returns.
    let src = unsafe { std::slice::from_raw_parts(buffer, len) };
    f(src);
}

wrap_life_span_handler! {
    pub struct NoPopups;

    impl LifeSpanHandler {
        // A deck's link with a target, window.open: never a second window of the engine.
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: ::std::os::raw::c_int,
            _target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: ::std::os::raw::c_int,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            1
        }
    }
}

wrap_download_handler! {
    pub struct NoDownloads;

    impl DownloadHandler {
        // A deck never saves a file to the computer.
        fn can_download(&self, _browser: Option<&mut Browser>, _url: Option<&CefString>, _request_method: Option<&CefString>) -> ::std::os::raw::c_int {
            0
        }
    }
}

wrap_dialog_handler! {
    pub struct NoFileChoosers;

    impl DialogHandler {
        // Nor does it ask the user for a file.
        fn on_file_dialog(
            &self,
            _browser: Option<&mut Browser>,
            _mode: FileDialogMode,
            _title: Option<&CefString>,
            _default_file_path: Option<&CefString>,
            _accept_filters: Option<&mut CefStringList>,
            _accept_extensions: Option<&mut CefStringList>,
            _accept_descriptions: Option<&mut CefStringList>,
            callback: Option<&mut FileDialogCallback>,
        ) -> ::std::os::raw::c_int {
            if let Some(c) = callback {
                c.cancel();
            }
            1
        }
    }
}

wrap_permission_handler! {
    pub struct NoPermissions;

    impl PermissionHandler {
        // Camera, microphone, location, notifications: always refused, never asked.
        fn on_request_media_access_permission(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _requesting_origin: Option<&CefString>,
            _requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> ::std::os::raw::c_int {
            if let Some(c) = callback {
                c.cancel();
            }
            1
        }

        fn on_show_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            _prompt_id: u64,
            _requesting_origin: Option<&CefString>,
            _requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> ::std::os::raw::c_int {
            if let Some(c) = callback {
                c.cont(PermissionRequestResult::DENY);
            }
            1
        }
    }
}

/// When Chromium's renderer or GPU process for a page ended abnormally (newest last).
fn crash_log() -> &'static Mutex<Vec<std::time::Instant>> {
    static LOG: std::sync::OnceLock<Mutex<Vec<std::time::Instant>>> = std::sync::OnceLock::new();
    LOG.get_or_init(|| Mutex::new(Vec::new()))
}

/// The crashes since the last call.
pub fn take_crashes() -> Vec<std::time::Instant> {
    std::mem::take(&mut *lock(crash_log()))
}

wrap_request_handler! {
    pub struct OnlyTheDeck;

    impl RequestHandler {
        // The page may reload itself and move around inside the deck; a link to anywhere else is
        // refused, so nothing a deck contains can take the stage to the web or to another app.
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: ::std::os::raw::c_int,
            _is_redirect: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            let url = request.map(|r| CefString::from(&r.url()).to_string()).unwrap_or_default();
            i32::from(!url.starts_with("lys://"))
        }

        fn on_render_process_terminated(&self, _browser: Option<&mut Browser>, _status: TerminationStatus, _error_code: ::std::os::raw::c_int, _error_string: Option<&CefString>) {
            // CEF reports only abnormal endings here: a crash, a kill, running out of memory.
            lock(crash_log()).push(std::time::Instant::now());
            crate::runtime::wake(None);
        }
    }
}

#[derive(Clone)]
pub struct DeckClient {
    render: RenderHandler,
}

wrap_client! {
    pub struct DeckClientBuilder {
        c: DeckClient,
    }

    impl Client {
        fn render_handler(&self) -> Option<RenderHandler> {
            Some(self.c.render.clone())
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(NoPopups::new())
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(OnlyTheDeck::new())
        }

        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(NoDownloads::new())
        }

        fn dialog_handler(&self) -> Option<DialogHandler> {
            Some(NoFileChoosers::new())
        }

        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(NoPermissions::new())
        }
    }
}

impl DeckClientBuilder {
    pub fn build(osr: Osr) -> Client {
        Self::new(DeckClient { render: OsrBuilder::new(osr) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32, v: u8) -> Vec<u8> {
        vec![v; (w * h * 4) as usize]
    }

    #[test]
    fn first_paint_takes_the_whole_frame() {
        let mut f = FrameBuf::default();
        f.merge(&img(4, 3, 9), 4, 3, &[[1, 1, 2, 2]]);
        assert_eq!((f.w, f.h, f.generation), (4, 3, 1));
        assert_eq!(f.dirty, Some([0, 0, 4, 3]));
        assert!(f.bgra.iter().all(|&b| b == 9));
    }

    #[test]
    fn later_paints_copy_only_the_dirty_rectangle_and_union_them() {
        let mut f = FrameBuf::default();
        f.merge(&img(4, 4, 1), 4, 4, &[]);
        f.dirty = None;
        f.merge(&img(4, 4, 7), 4, 4, &[[1, 1, 3, 2]]);
        f.merge(&img(4, 4, 8), 4, 4, &[[0, 3, 2, 4]]);
        assert_eq!(f.dirty, Some([0, 1, 3, 4]));
        let px = |x: usize, y: usize| f.bgra[(y * 4 + x) * 4];
        assert_eq!(px(1, 1), 7);
        assert_eq!(px(0, 3), 8);
        assert_eq!(px(0, 0), 1, "outside every rectangle the old pixels stay");
        assert_eq!(f.generation, 3);
    }

    #[test]
    fn a_resize_replaces_the_frame_and_a_short_buffer_is_ignored() {
        let mut f = FrameBuf::default();
        f.merge(&img(2, 2, 1), 2, 2, &[]);
        f.merge(&img(3, 3, 2), 3, 3, &[[0, 0, 1, 1]]);
        assert_eq!((f.w, f.h, f.dirty), (3, 3, Some([0, 0, 3, 3])));
        let g = f.generation;
        f.merge(&img(1, 1, 0), 5, 5, &[]);
        assert_eq!(f.generation, g, "a buffer smaller than w*h*4 is dropped");
    }
}
