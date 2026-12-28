//! Stage renderer lifecycle controller: owns the `StageHost`, live page handle, GPU/CPU texture
//! upload, frame-rate throttling, reload move queueing, and crash circuit-breaking independently
//! of `LythosApp`.

use std::time::{Duration, Instant};

use egui_wgpu::RenderState;
use lythos_engine::{DocState, Request, Session};

use crate::app::stage_size;
use crate::bridge::StageCommand;
use crate::stage::{KeyMods, PageId, PageRole, StageHost, StageInput, StageKey, StageSize};
use crate::texture::StageTexture;
use crate::thumbs::Thumbs;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CrashAction {
    None,
    Reload,
    Stopped,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameHints {
    pub playing: bool,
    pub manipulating: bool,
    pub thumbs_open: bool,
    pub presenting: bool,
    pub latex_open: bool,
}

pub struct StageRenderer {
    pub(crate) host: Box<dyn StageHost>,
    pub(crate) live: Option<(u64, PageId)>,
    pub(crate) tex: Option<StageTexture>,
    pointer: Option<(i32, i32)>,
    crashes: Vec<Instant>,
    /// Three crashes in a minute: no more automatic recovery.
    pub crash_stopped: bool,
    pub no_webgl: bool,
    page_fps: u32,
    pub(crate) window_focused: bool,
    fast_until: Option<Instant>,
    pub dropped_messages: u64,
    pub page_fonts: Vec<String>,
    restore_to: Option<(usize, f64)>,
    reloading_since: Option<Instant>,
    /// Moves asked of the stage while it was reloading, which the page would have dropped; they
    /// go in once it is ready.
    queued_moves: Vec<Request>,
}

impl StageRenderer {
    pub fn new(host: Box<dyn StageHost>) -> Self {
        Self {
            host,
            live: None,
            tex: None,
            pointer: None,
            crashes: Vec::new(),
            crash_stopped: false,
            no_webgl: false,
            page_fps: 60,
            window_focused: true,
            fast_until: None,
            dropped_messages: 0,
            page_fonts: Vec::new(),
            restore_to: None,
            reloading_since: None,
            queued_moves: Vec::new(),
        }
    }

    pub fn live_page(&self) -> Option<PageId> {
        self.live.map(|(_, page)| page)
    }

    pub fn live_uid(&self) -> Option<u64> {
        self.live.map(|(uid, _)| uid)
    }

    pub(crate) fn is_reloading(&self) -> bool {
        self.reloading_since.is_some()
    }

    pub(crate) fn pump(&mut self) {
        self.host.pump();
    }

    pub(crate) fn mark_busy(&mut self, now: Instant) {
        self.fast_until = Some(now + Duration::from_millis(1500));
    }

    pub(crate) fn stage_moving(&self, doc: Option<&DocState>, playing: bool) -> bool {
        self.live.is_some()
            && doc.is_some_and(|d| d.live.ready && (d.live.travelling || (d.live.phase == 2 && playing)))
    }

    /// Buffer an extra paint only during playback. Editing needs the latest frame.
    pub(crate) fn prepare_frame(&mut self, doc: Option<&DocState>, hints: FrameHints, now: Instant) {
        let Some((_, page)) = self.live else { return };
        let Some(d) = doc else { return };
        let waiting =
            d.live.ready && !d.live.travelling && (d.live.phase == 1 || !hints.playing && d.live.phase == 2);
        let active = hints.manipulating || hints.thumbs_open;
        let busy = self.fast_until.is_some_and(|t| now < t);
        // The audience can still be watching while the editor lacks focus.
        let unfocused = !self.window_focused && !hints.presenting;
        let want = if (waiting || unfocused) && !active && !busy { 10 } else { 60 };
        let buffer =
            want == 60 && self.stage_moving(Some(d), hints.playing) && !hints.manipulating && !hints.latex_open;
        self.host.present_frame(page, buffer);
        if self.page_fps != want {
            self.page_fps = want;
            self.host.set_frame_rate(page, want);
        }
    }

    /// A buffered paint still needs a turn when Chromium has no new work.
    /// Keep the slower safety timers for static and throttled pages.
    pub fn idle_repaint(&self, doc: Option<&DocState>, playing: bool) -> Duration {
        if self.page_fps <= 10 {
            Duration::from_millis(250)
        } else if self.stage_moving(doc, playing) {
            Duration::from_secs_f64(1.0 / f64::from(self.page_fps))
        } else {
            Duration::from_millis(100)
        }
    }

    pub(crate) fn check_crashes(&mut self, active: Option<&DocState>, now: Instant) -> CrashAction {
        let new = self.host.take_crashes();
        if new.is_empty() {
            return CrashAction::None;
        }
        self.crashes.extend(new);
        self.crashes.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        if self.crashes.len() >= 3 {
            self.crash_stopped = true;
            return CrashAction::Stopped;
        }
        if let Some(d) = active {
            self.restore_to = Some((d.live.cur, d.live.t));
            CrashAction::Reload
        } else {
            CrashAction::None
        }
    }

    pub fn restart_after_crashes(&mut self) {
        self.crashes.clear();
        self.crash_stopped = false;
    }

    /// All requests drained together describe the same committed archive.
    pub(crate) fn publish(&mut self, session: &mut Session) -> Result<(), String> {
        match session.synced_doc() {
            Ok(d) => {
                self.host.update(d.uid, d.archive());
                Ok(())
            }
            Err(e) => Err(format!("Cannot reload the stage. {e}")),
        }
    }

    pub(crate) fn reload(&mut self, doc: &DocState, thumbs: &mut Thumbs, now: Instant) {
        let size = stage_size(doc);
        self.reloading_since = Some(now);
        if let Some((_, page)) = self.live {
            self.host.resize(page, size);
            self.host.reload(page);
        }
        if let Some(page) = thumbs.page {
            self.host.resize(page, StageSize { scale: lythos_engine::thumbs::RENDER_SCALE, ..size });
            self.host.reload(page);
        }
        thumbs.restarting();
    }

    pub(crate) fn on_ready(&mut self, page: PageId, fonts: Vec<String>) {
        self.pointer = None;
        self.page_fonts = fonts;
        self.reloading_since = None;
        if let Some((shot, t)) = self.restore_to.take() {
            self.host.send(page, &StageCommand::Goto { shot, travel: false, time: Some(t) });
        }
        for r in std::mem::take(&mut self.queued_moves) {
            self.send_move(page, r);
        }
    }

    pub(crate) fn queue_or_send_move(&mut self, page: PageId, req: Request, now: Instant) {
        // A page drops movement messages while reloading.
        if self.reloading_since.is_some_and(|t| now.duration_since(t) < Duration::from_secs(20)) {
            self.queued_moves.push(req);
        } else {
            self.send_move(page, req);
        }
    }

    pub(crate) fn send_move(&mut self, page: PageId, req: Request) {
        match req {
            Request::Goto { shot, travel } => {
                self.host.send(page, &StageCommand::Goto { shot, travel, time: Some(0.0) })
            }
            Request::Time { t } => self.host.send(page, &StageCommand::Time(t)),
            Request::Key(name) => self.press_named_key(name),
            _ => {}
        }
    }

    pub(crate) fn send(&mut self, msg: &StageCommand<'_>) {
        if let Some((_, page)) = self.live {
            self.host.send(page, msg);
        }
    }

    pub(crate) fn input(&mut self, ev: StageInput) {
        if let Some((_, page)) = self.live {
            self.host.input(page, ev);
        }
    }

    pub(crate) fn sync_pointer(&mut self, hover: Option<(f64, f64)>) {
        let pixel = hover.map(|(x, y)| (x.round() as i32, y.round() as i32));
        if pixel == self.pointer {
            return;
        }
        self.pointer = pixel;
        self.input(match pixel {
            Some((x, y)) => StageInput::PointerMove { x, y, left_down: false },
            None => StageInput::PointerLeave,
        });
    }

    pub(crate) fn scroll(&mut self, delta: egui::Vec2) {
        if let Some((x, y)) = self.pointer
            && delta != egui::Vec2::ZERO
        {
            self.input(StageInput::Wheel { x, y, dx: delta.x as i32, dy: delta.y as i32 });
        }
    }

    pub(crate) fn press_key(&mut self, key: StageKey) {
        self.mark_busy(Instant::now());
        if let Some((_, page)) = self.live {
            self.host.input(page, StageInput::Key { key, down: true, mods: KeyMods::default() });
            self.host.input(page, StageInput::Key { key, down: false, mods: KeyMods::default() });
        }
    }

    pub(crate) fn press_named_key(&mut self, name: &str) {
        let key = match name {
            "Right" => StageKey::Right,
            "Left" => StageKey::Left,
            "Home" => StageKey::Home,
            "End" => StageKey::End,
            "Space" => StageKey::Space,
            "Enter" => StageKey::Enter,
            "PageDown" => StageKey::PageDown,
            "PageUp" => StageKey::PageUp,
            _ => return,
        };
        self.press_key(key);
    }

    pub(crate) fn open_live(&mut self, doc: &DocState) -> Result<PageId, String> {
        let page = self.host.open(doc.uid, doc.archive(), PageRole::Live, stage_size(doc))?;
        self.pointer = None;
        self.live = Some((doc.uid, page));
        Ok(page)
    }

    pub(crate) fn close_live(&mut self) -> Option<u64> {
        let (uid, page) = self.live.take()?;
        self.host.close(page);
        self.tex = None;
        Some(uid)
    }

    pub(crate) fn shutdown(&mut self, thumbs: &mut Thumbs) {
        if let Some((_, page)) = self.live.take() {
            self.host.close(page);
        }
        if let Some(page) = thumbs.page.take() {
            self.host.close(page);
        }
        let until = Instant::now() + Duration::from_millis(400);
        while Instant::now() < until {
            self.host.pump();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub(crate) fn upload_frame(&mut self, rs: &RenderState) {
        let Some((_, page)) = self.live else { return };
        if let Some(shared) = self.host.gpu_frame(page) {
            StageTexture::adopt(&mut self.tex, rs, shared);
            return;
        }
        let dirty = self.host.take_dirty(page);
        let tex = &mut self.tex;
        self.host.with_frame(page, &mut |f| {
            let fresh = StageTexture::ensure(tex, rs, f.w, f.h);
            let Some(t) = tex.as_mut() else { return };
            let rect = if fresh { Some([0, 0, f.w, f.h]) } else { dirty };
            if let Some(rect) = rect {
                t.write(rs, f.bgra, rect);
                t.generation = f.generation;
            }
        });
    }

    /// The displayed live frame as owned BGRA pixels, for automation and the self-test.
    pub fn capture_frame(&self) -> Option<(u32, u32, Vec<u8>)> {
        let (_, page) = self.live?;
        let mut out = None;
        self.host.with_frame(page, &mut |f| out = Some((f.w, f.h, f.bgra.to_vec())));
        out
    }

    pub(crate) fn reset_for_deck(&mut self) {
        self.restore_to = None;
        self.reloading_since = None;
        self.queued_moves.clear();
        self.no_webgl = false;
        self.page_fonts.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::{NullLog, NullStage};
    use serde_json::json;

    fn doc_session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let uid = s.doc().unwrap().uid;
        s.stage_ready(uid, vec![lythos_engine::ShotInfo { key: "s0".into(), ..Default::default() }], 2, vec![]);
        s
    }

    #[test]
    fn three_crashes_within_a_minute_trip_the_circuit_breaker() {
        let log = std::rc::Rc::new(std::cell::RefCell::new(NullLog::default()));
        let mut r = StageRenderer::new(Box::new(NullStage::with_log(log.clone())));
        let s = doc_session();
        let t0 = Instant::now();

        log.borrow_mut().crashes.push(t0);
        assert_eq!(r.check_crashes(s.active(), t0), CrashAction::Reload);
        assert!(!r.crash_stopped);

        log.borrow_mut().crashes.push(t0 + Duration::from_secs(10));
        assert_eq!(r.check_crashes(s.active(), t0 + Duration::from_secs(10)), CrashAction::Reload);
        assert!(!r.crash_stopped);

        log.borrow_mut().crashes.push(t0 + Duration::from_secs(20));
        assert_eq!(r.check_crashes(s.active(), t0 + Duration::from_secs(20)), CrashAction::Stopped);
        assert!(r.crash_stopped);

        r.restart_after_crashes();
        assert!(!r.crash_stopped);
        assert_eq!(r.check_crashes(s.active(), t0 + Duration::from_secs(25)), CrashAction::None);
    }

    #[test]
    fn moves_requested_during_reload_queue_and_flush_on_ready() {
        let log = std::rc::Rc::new(std::cell::RefCell::new(NullLog::default()));
        let mut r = StageRenderer::new(Box::new(NullStage::with_log(log.clone())));
        let s = doc_session();
        let mut thumbs = Thumbs::default();
        let page = r.open_live(s.active().unwrap()).unwrap();
        let t0 = Instant::now();

        let hover = Some((1.1, 2.9));
        r.sync_pointer(hover);
        r.sync_pointer(hover);
        assert_eq!(log.borrow().inputs.len(), 1);
        r.reload(s.active().unwrap(), &mut thumbs, t0);
        assert!(r.is_reloading());
        r.queue_or_send_move(page, Request::Goto { shot: 0, travel: false }, t0 + Duration::from_secs(1));
        assert!(log.borrow().sent.is_empty());

        r.on_ready(page, vec!["Inter".into()]);
        r.sync_pointer(hover);
        assert_eq!(log.borrow().inputs.len(), 2, "the new page needs the stationary pointer");
        r.scroll(egui::vec2(0.0, 8.0));
        r.sync_pointer(None);
        r.scroll(egui::vec2(0.0, 8.0));
        assert_eq!(
            &log.borrow().inputs[2..],
            &[StageInput::Wheel { x: 1, y: 3, dx: 0, dy: 8 }, StageInput::PointerLeave]
        );
        assert!(!r.is_reloading());
        assert_eq!(r.page_fonts, vec!["Inter"]);
        assert_eq!(log.borrow().sent.len(), 1);
        assert_eq!(log.borrow().sent[0]["op"], "goto");
    }

    #[test]
    fn frame_rate_throttles_when_unfocused_and_stays_at_60_while_presenting() {
        let log = std::rc::Rc::new(std::cell::RefCell::new(NullLog::default()));
        let mut r = StageRenderer::new(Box::new(NullStage::with_log(log)));
        let s = doc_session();
        r.open_live(s.active().unwrap()).unwrap();
        let t0 = Instant::now();

        r.window_focused = false;
        let base = FrameHints {
            playing: true,
            manipulating: false,
            thumbs_open: false,
            presenting: false,
            latex_open: false,
        };
        r.prepare_frame(s.active(), base, t0);
        assert_eq!(r.idle_repaint(s.active(), true), Duration::from_millis(250));

        // Presenting keeps 60 Hz even when the editor window is unfocused.
        r.prepare_frame(s.active(), FrameHints { presenting: true, ..base }, t0);
        assert_eq!(r.idle_repaint(s.active(), true), Duration::from_millis(100));
    }
}
