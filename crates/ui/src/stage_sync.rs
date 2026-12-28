//! Bridge message pumping, live/thumbnail page synchronization and engine-request forwarding.

use std::time::{Duration, Instant};

use lythos_engine::Request;
use serde_json::Value;

use crate::app::{LythosApp, stage_size};
use crate::bridge::{self, PageMsg, StageCommand};
use crate::stage::{PageRole, StageInput, StageKey, StageSize};
use crate::thumbs::Thumbs;
use crate::toast::Toast;

impl LythosApp {
    pub(crate) fn stash_thumbs(&mut self) {
        let Some(uid) = self.thumbs.doc else { return };
        if !self.thumbs.is_empty() && self.session.document(uid).is_some() {
            self.session.thumbs.insert(uid, self.thumbs.export());
        }
    }

    pub(crate) fn pump_bridge(&mut self, ctx: &egui::Context) {
        for (page, raw) in self.renderer.host.drain() {
            let Some(msg) = bridge::parse(&raw) else {
                self.renderer.dropped_messages += 1;
                continue;
            };
            let live = self.renderer.live.filter(|(_, p)| *p == page).map(|(uid, _)| uid);
            let thumb = self.thumbs.page == Some(page);
            // Background pages can finish renders and report errors, but cannot drive the editor.
            let Some(uid) = live else {
                match msg {
                    PageMsg::Ready { .. } if thumb => self.thumbs.page_ready = true,
                    PageMsg::Ready { shots, .. } => self.export_ready(page, &shots),
                    PageMsg::Settled { id, .. } if thumb => {
                        self.thumbs.on_settled(id, self.renderer.host.as_ref())
                    }
                    PageMsg::Settled { id, texts } => self.export_settled(page, id, texts),
                    PageMsg::Error(message) => {
                        self.export_error(page, &message);
                        self.errors.push(message);
                    }
                    PageMsg::NoGl => self.export_error(page, "WebGL is unavailable"),
                    _ => {}
                }
                continue;
            };
            // A reopened block can receive late messages from its previous edit.
            if let Some(id) = raw.get("editId").and_then(Value::as_u64)
                && !self.edit.accepts_edit_id(id)
            {
                continue;
            }
            if matches!(msg, PageMsg::Nav { .. } | PageMsg::Time { .. } | PageMsg::Rects(_))
                && self.session.document(uid).is_some_and(|d| d.live.awaiting_shots())
            {
                continue;
            }
            match msg {
                PageMsg::Ready { shots, level, groups, labels, fonts } => {
                    if !self.session.stage_ready(uid, shots, level, groups) {
                        continue;
                    }
                    self.scene.cancel_frame();
                    self.renderer.on_ready(page, fonts);
                    self.session.stage_labels(uid, labels);
                    self.auto_release();
                    self.start_thumbs(ctx, uid);
                }
                PageMsg::NoGl => self.renderer.no_webgl = true,
                PageMsg::Strings(list) => self.session.stage_strings(uid, list),
                PageMsg::Rects(r) => self.session.stage_rects(uid, r),
                PageMsg::Time { shot, t, phase, travelling } => {
                    self.session.stage_time(uid, shot, t, phase, travelling)
                }
                PageMsg::Nav { shot } => {
                    self.scene.cancel_frame();
                    if self.commit_burst() {
                        self.session.stage_nav(uid, shot);
                        self.end_edit();
                    } else if let Some(d) = self.session.document(uid) {
                        self.renderer
                            .host
                            .send(page, &StageCommand::Goto { shot: d.selection.shot, travel: false, time: None });
                    }
                }
                PageMsg::TextLimit { slide, block } => {
                    self.handle_text_input(slide, block, raw["sequence"].as_u64(), None)
                }
                PageMsg::TextInput { slide, block, html } => {
                    self.handle_text_input(slide, block, raw["sequence"].as_u64(), Some(html))
                }
                PageMsg::SelState(st) => self.edit.on_sel_state(st),
                PageMsg::Clip { text, .. } => self.edit.pending_clip = Some(text),
                PageMsg::Fullscreen { on } => self.present.want_fullscreen = Some(on),
                PageMsg::TexResult(r) => self.on_tex_result(r),
                PageMsg::CamSampled { id, authored } => self.on_cam_sampled(id, authored),
                PageMsg::CamState { pos, target, fov } => self.on_cam_state(pos, target, fov),
                PageMsg::CamFramed { id, spheres } => self.on_cam_framed(id, spheres),
                PageMsg::LabelPicked(l) => self.on_label_picked(l),
                PageMsg::EditDollar { tex, back } => self.on_dollar(tex, back),
                PageMsg::EditCommit => self.end_edit(),
                PageMsg::EditEnded
                    if self.edit.active.as_ref().is_some_and(crate::editing::Editing::is_ending) =>
                {
                    self.finish_edit()
                }
                PageMsg::EditNeighbour { forward } => self.edit_neighbour(forward),
                PageMsg::EditFail(why) => {
                    if self.commit_burst() {
                        self.edit.active = None;
                    }
                    self.toast = Some(Toast::error(format!("This block cannot be edited in place: {why}")));
                }
                PageMsg::Error(m) => {
                    self.session.stage_error(uid, m.clone());
                    self.errors.push(m);
                }
                _ => {}
            }
        }
    }

    fn start_thumbs(&mut self, ctx: &egui::Context, uid: u64) {
        let Some(d) = self.session.document(uid) else { return };
        let count = d.live.shots.len();
        if count == 0 {
            return;
        }
        if let Some(old) = self.thumbs.close_page() {
            self.renderer.host.close(old);
        }
        let base = lythos_engine::thumbs::base_hash(d);
        let fingerprint = |i| lythos_engine::thumbs::fingerprint_with(base, d, i);
        if self.thumbs.doc == Some(uid) {
            self.thumbs.follow(&d.live.shots);
            self.thumbs.resize(count);
            let stale: Vec<_> =
                (0..count).filter(|&i| self.thumbs.fingerprint_of(i) != Some(fingerprint(i).as_str())).collect();
            self.thumbs.mark_stale(stale);
        } else {
            self.thumbs.start(count, d.live.cur);
            self.thumbs.doc = Some(uid);
            self.thumbs.follow(&d.live.shots);
            for (i, fp, jpg) in self.session.thumbnails(uid) {
                if i < count && fp == fingerprint(i) {
                    self.thumbs.seed(ctx, i, fp, jpg);
                }
            }
        }
    }

    fn open_thumb_page(&mut self) {
        let Some((uid, _)) = self.renderer.live else { return };
        let Some(d) = self.session.document(uid) else { return };
        let size = StageSize { scale: lythos_engine::thumbs::RENDER_SCALE, ..stage_size(d) };
        match self.renderer.host.open(uid, d.archive(), PageRole::Thumb, size) {
            Ok(page) => {
                self.thumbs.page = Some(page);
                self.thumbs.page_ready = false;
                // A new page must not take the keyboard from the one being edited.
                if self.edit.is_active()
                    && let Some((_, live)) = self.renderer.live
                {
                    self.renderer.host.input(live, StageInput::Focus(true));
                }
            }
            Err(e) => self.errors.push(e),
        }
    }

    fn show_stored_thumbs(&mut self, ctx: &egui::Context) {
        let Some(d) = self.session.active() else { return };
        let uid = d.uid;
        if self.thumbs.doc == Some(uid) {
            return;
        }
        let stored = self.session.thumbnails(d.uid);
        let Some(count) = stored.iter().map(|(i, _, _)| i + 1).max() else {
            return;
        };
        self.thumbs.start(count, 0);
        self.thumbs.doc = Some(uid);
        for (i, fp, jpg) in stored {
            self.thumbs.seed(ctx, i, fp, jpg);
        }
        self.thumbs.hold();
    }

    pub(crate) fn advance_thumbs(&mut self, ctx: &egui::Context) {
        self.show_stored_thumbs(ctx);
        if let Some(delay) = self.thumbs.delay(Instant::now()) {
            ctx.request_repaint_after(delay);
            return;
        }
        if self.thumbs.page.is_none() {
            // Close the thumbnail page when idle to free its renderer.
            if self.renderer.live.is_some() && !self.thumbs.is_empty() && self.thumbs.remaining() > 0 {
                self.open_thumb_page();
            }
            return;
        }
        let Some(d) = self.session.active() else { return };
        let info =
            |i: usize| (d.live.shots.get(i).map_or(7.0, |s| s.poster), lythos_engine::thumbs::fingerprint(d, i));
        if self.thumbs.advance(ctx, self.renderer.host.as_mut(), &info) {
            ctx.request_repaint_after(Duration::from_millis(30));
        } else if let Some(page) = self.thumbs.close_page() {
            self.renderer.host.close(page);
        }
    }

    pub(crate) fn publish_stage(&mut self) -> bool {
        match self.renderer.publish(&mut self.session) {
            Ok(()) => true,
            Err(msg) => {
                self.toast = Some(Toast::error(msg));
                false
            }
        }
    }

    fn block_changed(&mut self, slide: usize, block: Option<usize>) {
        let Some(d) = self.session.active() else { return };
        self.thumbs
            .mark_stale(d.live.shots.iter().enumerate().filter_map(|(i, s)| (s.card == slide).then_some(i)));

        // The live page already shows the draft. Redrawing it would move the caret.
        let editing = self.edit.is_editing_block(slide, block);
        let msg = d.slide(slide).filter(|_| d.has_runtime()).and_then(|card| match block {
            Some(i) => card.blocks.get(i).map(|data| StageCommand::SetBlock { slide, block: i, data }),
            None => Some(StageCommand::SetCard { slide, data: card }),
        });
        if let Some(msg) = msg {
            if !editing && let Some((_, page)) = self.renderer.live {
                self.renderer.host.send(page, &msg);
            }
            if let Some(page) = self.thumbs.page {
                self.renderer.host.send(page, &msg);
            }
        } else if !editing {
            self.reload_pages();
        }
    }

    fn stage_changed(&mut self) {
        let Some(d) = self.session.active() else { return };
        let msg = StageCommand::SetStage { stage: d.stage() };
        for page in self.renderer.live.iter().map(|(_, page)| *page).chain(self.thumbs.page) {
            self.renderer.host.send(page, &msg);
        }
        // A deck-wide setting such as the palette can change every thumbnail.
        let base = lythos_engine::thumbs::base_hash(d);
        let mut stale = vec![d.live.cur];
        stale.extend((0..d.live.shots.len()).filter(|&i| {
            self.thumbs.fingerprint_of(i).is_some_and(|f| f != lythos_engine::thumbs::fingerprint_with(base, d, i))
        }));
        self.thumbs.mark_stale(stale);
    }

    pub(crate) fn reload_pages(&mut self) {
        self.scene.cancel_frame();
        if self.session.active().is_none() {
            return;
        }
        let now = Instant::now();
        self.scene.rebuilding = Some(now);
        self.auto_hold();
        if let Some(d) = self.session.active() {
            self.renderer.reload(d, &mut self.thumbs, now);
        }
    }

    pub(crate) fn forward_requests(&mut self) {
        let Some((_, page)) = self.renderer.live else {
            let _ = self.session.take_requests();
            return;
        };
        let requests = self.session.take_requests();
        if !requests.is_empty() {
            self.renderer.mark_busy(Instant::now());
        }
        let now = Instant::now();
        let mut published = false;
        let mut reloaded = false;
        for r in requests {
            if matches!(r, Request::Reload | Request::Stage | Request::Block { .. } | Request::Card { .. }) {
                if reloaded || (!published && !self.publish_stage()) {
                    continue;
                }
                published = true;
            }
            match r {
                Request::Block { slide, block } => self.block_changed(slide, Some(block)),
                Request::Card { slide } => self.block_changed(slide, None),
                Request::Reload => {
                    self.reload_pages();
                    reloaded = true;
                }
                Request::Stage => self.stage_changed(),
                Request::Goto { .. } | Request::Time { .. } | Request::Key(_) => {
                    self.renderer.queue_or_send_move(page, r, now);
                }
            }
        }
        if !self.renderer.is_reloading()
            && let Some((slide, block, point)) = self.edit.edit_when_drawn.take()
        {
            self.begin_edit(slide, block, point);
        }
    }

    pub(crate) fn sync_stage(&mut self) {
        let active = self.session.active().map(|d| d.uid);
        if self.renderer.live_uid() == active {
            return;
        }
        if let Some(uid) = self.renderer.close_live() {
            self.keep_thumbnails(uid);
            self.switch_code(uid, active);
        }
        if let Some(page) = self.thumbs.page.take() {
            self.renderer.host.close(page);
        }
        let gap = self.thumbs.gap;
        self.thumbs = Thumbs::default();
        self.thumbs.gap = gap;
        self.forget_half_done_work();
        let Some(d) = self.session.active() else { return };
        if let Err(e) = self.renderer.open_live(d) {
            self.errors.push(e.clone());
            self.toast = Some(Toast::error(format!("The stage could not start: {e}")));
        }
    }

    /// Pending gestures and edits belong to the outgoing deck.
    fn forget_half_done_work(&mut self) {
        self.eq = Default::default();
        self.scene.reset_for_deck();
        self.interaction = Default::default();
        self.edit.reset_for_deck();
        self.renderer.reset_for_deck();
        self.docs.reset_for_deck();
        self.ui.pane_hidden = true;
        self.ui.picks.clear();
        self.ui.pick_anchor = None;
        self.ui.pane_focus = false;
        self.ui.section_edit = None;
    }

    fn keep_thumbnails(&mut self, uid: u64) {
        if self.thumbs.doc != Some(uid) || self.thumbs.done() == 0 {
            return;
        }
        self.stash_thumbs();
    }

    pub fn shutdown_stage(&mut self) {
        self.renderer.shutdown(&mut self.thumbs);
    }

    /// The displayed live frame as owned BGRA pixels, for automation and the self-test.
    pub fn capture_stage(&self) -> Option<(u32, u32, Vec<u8>)> {
        self.renderer.capture_frame()
    }

    pub fn press_stage_key(&mut self, key: StageKey) {
        self.renderer.press_key(key);
    }
}
