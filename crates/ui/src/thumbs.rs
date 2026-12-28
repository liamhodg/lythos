use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::bridge::StageCommand;
use crate::stage::{PageId, StageHost};
use lythos_archive::Bytes;

const SETTLE_TIMEOUT: Duration = Duration::from_secs(10);

struct Pending {
    shot: usize,
    fp: String,
    phase: Phase,
}

enum Phase {
    Settling { id: u64, since: Instant },
    Capturing { min_generation: u64 },
}

#[derive(Clone)]
enum Source {
    Raw(Arc<egui::ColorImage>),
    Jpeg(Bytes),
}

#[derive(Clone, Default)]
struct Slot {
    // Keep the previous picture on screen while its replacement is queued.
    texture: Option<egui::TextureHandle>,
    source: Option<(String, Source)>,
}

#[derive(Default)]
pub struct Thumbs {
    pub page: Option<PageId>,
    pub doc: Option<u64>,
    pub page_ready: bool,
    queue: VecDeque<usize>,
    pending: Option<Pending>,
    next_id: u64,
    slots: Vec<Slot>,
    pub started: Option<Instant>,
    pub finished_after: Option<Duration>,
    pub skipped: Vec<usize>,
    pub gap: Option<Duration>,
    awake: bool,
    next_at: Option<Instant>,
    keys: Vec<String>,
}

const GAP: Duration = Duration::from_millis(120);

pub const REFRESH_AFTER: Duration = Duration::from_millis(400);

impl Thumbs {
    pub fn start(&mut self, count: usize, first: usize) {
        let gap = self.gap;
        *self = Thumbs {
            gap,
            slots: vec![Slot::default(); count],
            started: Some(Instant::now()),
            ..Default::default()
        };
        let first = first.min(count);
        self.queue = (first..count).chain(0..first).collect();
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn texture(&self, shot: usize) -> Option<&egui::TextureHandle> {
        self.slots.get(shot)?.texture.as_ref()
    }

    pub fn raw(&self, shot: usize) -> Option<&egui::ColorImage> {
        match &self.slots.get(shot)?.source.as_ref()?.1 {
            Source::Raw(img) => Some(img),
            Source::Jpeg(_) => None,
        }
    }

    pub(crate) fn paint(
        &self,
        ui: &egui::Ui,
        t: &crate::theme::Tokens,
        shot: usize,
        rect: egui::Rect,
        radius: f32,
        label: Option<&str>,
    ) {
        let painter = ui.painter();
        if let Some(tex) = self.texture(shot) {
            painter.image(
                tex.id(),
                rect,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            painter.rect_filled(rect, radius, t.card);
            if let Some(label) = label {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    label,
                    crate::theme::font(11.0),
                    t.text_faint,
                );
            }
        }
    }

    /// A replacement page cannot acknowledge the old request or reuse its frame counter.
    pub(crate) fn restarting(&mut self) {
        self.page_ready = false;
        if let Some(p) = self.pending.take()
            && !self.queue.contains(&p.shot)
        {
            self.queue.push_front(p.shot);
        }
    }

    pub(crate) fn close_page(&mut self) -> Option<PageId> {
        self.restarting();
        self.awake = false;
        self.page.take()
    }

    pub fn hold(&mut self) {
        self.queue.clear();
    }

    pub fn resize(&mut self, count: usize) {
        self.slots.resize_with(count, Slot::default);
        self.queue.retain(|&i| i < count);
        if self.pending.as_ref().is_some_and(|p| p.shot >= count) {
            self.pending = None;
        }
    }

    pub fn seed(&mut self, ctx: &egui::Context, shot: usize, fp: String, jpg_bytes: Bytes) -> bool {
        let Some(slot) = self.slots.get_mut(shot) else { return false };
        let Some(img) = decode_jpeg(&jpg_bytes) else { return false };
        slot.texture = Some(ctx.load_texture(format!("shot-{shot}"), img, egui::TextureOptions::LINEAR));
        slot.source = Some((fp, Source::Jpeg(jpg_bytes)));
        self.queue.retain(|&i| i != shot);
        self.check_finished();
        true
    }

    fn check_finished(&mut self) {
        if self.remaining() == 0 && self.finished_after.is_none() {
            self.finished_after = self.started.map(|s| s.elapsed());
        }
    }

    /// Finish the shot already in flight. Leave the thumbnail renderer asleep
    /// between shots while the user is editing, even during a full refresh.
    pub(crate) fn delay(&self, now: Instant) -> Option<Duration> {
        if self.pending.is_some() {
            return None;
        }
        self.next_at?.checked_duration_since(now).filter(|d| !d.is_zero())
    }

    fn defer_until(&mut self, at: Instant) {
        self.next_at = Some(self.next_at.map_or(at, |t| t.max(at)));
    }

    /// For a save: the thumbnails that are current, encoded.
    pub fn export(&mut self) -> lythos_engine::thumbs::ThumbCache {
        self.slots
            .iter_mut()
            .map(|slot| {
                let (fp, source) = slot.source.as_mut()?;
                let bytes = match source {
                    Source::Raw(img) => {
                        let bytes = Bytes::from(encode_jpeg(img)?);
                        *source = Source::Jpeg(bytes.clone());
                        bytes
                    }
                    Source::Jpeg(bytes) => bytes.clone(),
                };
                Some((fp.clone(), bytes))
            })
            .collect()
    }

    /// Stage changes can invalidate a capture before it has produced its first frame.
    pub fn fingerprint_of(&self, shot: usize) -> Option<&str> {
        if let Some(p) = &self.pending
            && p.shot == shot
        {
            return Some(&p.fp);
        }
        self.slots.get(shot)?.source.as_ref().map(|(fp, _)| fp.as_str())
    }

    pub fn follow(&mut self, shots: &[lythos_engine::ShotInfo]) {
        if self.keys.iter().eq(shots.iter().map(|shot| &shot.key)) {
            return;
        }
        let before = std::mem::replace(&mut self.keys, shots.iter().map(|s| s.key.clone()).collect());
        if before.is_empty() {
            return;
        }
        // Keep the first match even if a legacy deck repeats a key.
        let old: HashMap<_, _> = before.into_iter().zip(std::mem::take(&mut self.slots)).rev().collect();
        self.slots = self.keys.iter().map(|key| old.get(key).cloned().unwrap_or_default()).collect();
        self.pending = None;
        self.queue.clear();
        let missing: Vec<_> = (0..self.len()).filter(|&i| self.slots[i].source.is_none()).collect();
        self.mark_stale(missing);
    }

    pub fn mark_stale(&mut self, shots: impl IntoIterator<Item = usize>) {
        let deadline = Instant::now() + REFRESH_AFTER;
        for i in shots {
            let Some(slot) = self.slots.get_mut(i) else { continue };
            slot.source = None;
            if !self.queue.contains(&i) {
                self.queue.push_back(i);
            }
            self.defer_until(deadline);
        }
    }

    pub fn remaining(&self) -> usize {
        self.queue.len() + usize::from(self.pending.is_some())
    }

    pub fn done(&self) -> usize {
        self.slots.iter().filter(|slot| slot.texture.is_some()).count()
    }

    pub fn on_settled(&mut self, id: u64, stage: &dyn StageHost) {
        let Some(p) = &mut self.pending else { return };
        if matches!(p.phase, Phase::Settling { id: want, .. } if id == want) {
            let generation = self.page.and_then(|page| stage.frame_info(page)).map_or(0, |f| f.0);
            p.phase = Phase::Capturing { min_generation: generation + 8 };
        }
    }

    pub fn advance(
        &mut self,
        ctx: &egui::Context,
        stage: &mut dyn StageHost,
        info: &dyn Fn(usize) -> (f64, String),
    ) -> bool {
        let Some(page) = self.page else { return false };
        if !self.page_ready {
            return true;
        }
        if let Some(p) = &mut self.pending {
            match p.phase {
                Phase::Settling { since, .. } => {
                    if since.elapsed() <= SETTLE_TIMEOUT {
                        return true;
                    }
                    self.skipped.push(p.shot);
                }
                Phase::Capturing { min_generation } => {
                    let shot = p.shot;
                    // An edit may have queued this shot again while the page settled.
                    if !self.queue.contains(&shot) {
                        let mut image = None;
                        stage.with_frame(page, &mut |f| {
                            if f.generation >= min_generation {
                                image = Some(Arc::new(downsample(&f)));
                            }
                        });
                        let Some(img) = image else { return true };
                        let slot = &mut self.slots[shot];
                        slot.texture = Some(ctx.load_texture(
                            format!("shot-{shot}"),
                            img.clone(),
                            egui::TextureOptions::LINEAR,
                        ));
                        slot.source = Some((std::mem::take(&mut p.fp), Source::Raw(img)));
                    }
                    self.defer_until(Instant::now() + self.gap.unwrap_or(GAP));
                    if self.awake {
                        stage.set_active(page, false);
                        self.awake = false;
                    }
                }
            }
            self.pending = None;
        }
        self.check_finished();
        if let Some(delay) = self.delay(Instant::now()) {
            ctx.request_repaint_after(delay);
            return true;
        }
        if let Some(shot) = self.queue.pop_front() {
            if !self.awake {
                stage.set_active(page, true);
                self.awake = true;
            }
            self.next_id += 1;
            let id = self.next_id;
            let (t, fp) = info(shot);
            stage.send(page, &StageCommand::Settle { id, shot, t });
            self.pending = Some(Pending { shot, fp, phase: Phase::Settling { id, since: Instant::now() } });
        }
        self.remaining() > 0
    }
}

/// Average each 2 × 2 block to keep fine lines from shimmering in a thumbnail.
fn downsample(f: &crate::stage::Frame<'_>) -> egui::ColorImage {
    let (w, h) = ((f.w / 2) as usize, (f.h / 2) as usize);
    let stride = f.w as usize * 4;
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let start = 2 * y * stride + 8 * x;
            let mean = |c: usize| {
                let i = start + c;
                [i, i + 4, i + stride, i + stride + 4].into_iter().map(|j| u16::from(f.bgra[j])).sum::<u16>() / 4
            };
            pixels.push(egui::Color32::from_rgb(mean(2) as u8, mean(1) as u8, mean(0) as u8));
        }
    }
    egui::ColorImage::new([w, h], pixels)
}

fn decode_jpeg(bytes: &[u8]) -> Option<egui::ColorImage> {
    let (rgb, w, h) = crate::picture::decode_jpeg(bytes)?;
    Some(egui::ColorImage::from_rgb([w, h], &rgb[..w * h * 3]))
}

fn encode_jpeg(img: &egui::ColorImage) -> Option<Vec<u8>> {
    let rgb: Vec<u8> = img.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    crate::picture::encode_jpeg(&rgb, img.size, 80)
}

#[cfg(test)]
mod tests {
    #[test]
    fn edits_defer_queued_thumbnails_but_let_the_current_shot_finish() {
        let mut t = Thumbs::default();
        t.start(3, 0);
        t.mark_stale([2]);
        let edited = t.next_at.unwrap() - REFRESH_AFTER;
        assert_eq!(t.delay(edited), Some(REFRESH_AFTER));
        t.pending = Some(capturing(0));
        assert_eq!(t.delay(edited), None);
        t.pending = None;
        t.defer_until(edited + GAP);
        assert_eq!(t.delay(edited + GAP), Some(REFRESH_AFTER - GAP));
        assert_eq!(t.delay(edited + REFRESH_AFTER), None);
        assert_eq!(t.remaining(), 3);
    }

    #[test]
    fn deleting_slides_while_pictures_are_in_flight_leaves_no_stale_index() {
        let mut t = Thumbs::default();
        t.start(30, 0);
        t.mark_stale([29, 28]);
        t.pending = Some(capturing(29));
        t.resize(29);
        assert_eq!(t.len(), 29);
        assert!(t.pending.is_none());
        assert!(!t.queue.contains(&29));
        t.mark_stale([29, 40]);
        assert!(t.fingerprint_of(29).is_none());
    }

    use super::*;

    #[test]
    fn pictures_follow_their_shots_when_the_order_changes() {
        let mut t = Thumbs::default();
        t.start(3, 0);
        let shot = |key: &str| lythos_engine::ShotInfo { key: key.into(), ..Default::default() };
        t.follow(&["a", "b", "c"].map(shot));
        for i in [0, 2] {
            t.slots[i].source = Some((format!("fp{i}"), Source::Jpeg(vec![i as u8].into())));
        }
        t.follow(&["c", "a", "b"].map(shot));
        let cache = t.export();
        assert_eq!(cache, [Some(("fp2".into(), vec![2].into())), Some(("fp0".into(), vec![0].into())), None]);
        assert_eq!(t.queue, [2]);
    }

    fn capturing(shot: usize) -> Pending {
        Pending { shot, fp: "in flight".into(), phase: Phase::Capturing { min_generation: 1 } }
    }

    #[test]
    fn edits_during_capture_keep_the_preview_but_never_save_obsolete_pixels() {
        use crate::stage::{NullStage, PageRole, StageSize};
        let ctx = egui::Context::default();
        let mut stage = NullStage::default();
        let mut t = Thumbs::default();
        t.start(1, 0);
        t.page = Some(
            stage.open(1, &Default::default(), PageRole::Thumb, StageSize { w: 4, h: 4, scale: 1.0 }).unwrap(),
        );
        t.page_ready = true;
        t.hold();
        let info = |_| (3.0, "new".to_owned());
        t.pending = Some(capturing(0));
        assert_eq!(t.fingerprint_of(0), Some("in flight"));
        t.advance(&ctx, &mut stage, &info);
        let previous = t.texture(0).unwrap().id();
        let cache = t.export();
        assert!(cache[0].is_some());
        assert_eq!(t.export(), cache);

        t.pending = Some(capturing(0));
        t.mark_stale([0, 0]);
        assert!(t.advance(&ctx, &mut stage, &info));
        assert_eq!(t.texture(0).unwrap().id(), previous);
        assert_eq!(t.remaining(), 1);
        assert_eq!(t.export(), [None]);
        t.next_at = None;
        t.advance(&ctx, &mut stage, &info);
        assert_eq!(t.pending.as_ref().unwrap().fp, "new");
    }

    #[test]
    fn reloading_reissues_a_capture_and_ignores_the_old_settle_reply() {
        let mut t = Thumbs::default();
        t.start(2, 0);
        t.page = Some(PageId(1));
        t.page_ready = true;
        let mut stage = crate::NullStage::default();
        let ctx = egui::Context::default();
        let info = |_| (2.0, "test".into());
        t.advance(&ctx, &mut stage, &info);
        t.on_settled(1, &stage);
        t.restarting();
        assert!(!t.page_ready && t.pending.is_none());
        assert_eq!(t.queue, [0, 1]);
        t.page_ready = true;
        t.advance(&ctx, &mut stage, &info);
        t.on_settled(1, &stage);
        assert!(matches!(t.pending.unwrap().phase, Phase::Settling { id: 2, .. }));
    }

    #[test]
    fn downsampling_averages_the_four_bgra_pixels_in_rgb_order() {
        let f = crate::stage::Frame {
            w: 2,
            h: 2,
            generation: 0,
            bgra: &[1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255],
        };
        assert_eq!(downsample(&f).pixels, [egui::Color32::from_rgb(7, 6, 5)]);
    }

    #[test]
    fn the_shots_around_the_current_one_come_first() {
        let mut t = Thumbs::default();
        t.start(6, 3);
        let order: Vec<usize> = t.queue.iter().copied().collect();
        assert_eq!(order, [3, 4, 5, 0, 1, 2]);
        assert_eq!((t.remaining(), t.done()), (6, 0));
    }
}
