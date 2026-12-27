//! Shot thumbnails. A second, small page of the same deck is sent to each shot's poster time in
//! turn; once it reports the shot settled, the first fresh frame becomes the thumbnail.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::bridge::StageCommand;
use crate::stage::{PageId, StageHost};

/// A shot that does not settle in this long is skipped.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(10);

enum Pending {
    /// `settle` sent; waiting for the page to answer `settled`.
    Settling { id: u64, shot: usize, since: Instant },
    /// Settled; waiting for a frame painted at least two paints later.
    Capturing { shot: usize, min_generation: u64 },
}

#[derive(Default)]
pub struct Thumbs {
    pub page: Option<PageId>,
    /// The deck these pictures belong to.
    pub doc: Option<u64>,
    pub page_ready: bool,
    queue: VecDeque<usize>,
    pending: Option<Pending>,
    next_id: u64,
    /// One slot per shot; filled as they finish.
    pub images: Vec<Option<egui::TextureHandle>>,
    pub started: Option<Instant>,
    pub finished_after: Option<Duration>,
    /// Shots that did not settle.
    pub skipped: Vec<usize>,
    /// Shots whose card changed, and when: they are redone 400 ms after the last edit.
    stale: std::collections::HashMap<usize, Instant>,
    /// Rest between two shots (tests set it to nothing).
    pub gap: Option<Duration>,
    /// The page is rendering (it sleeps between shots).
    awake: bool,
    /// The next shot waits until then, so playback on the live page keeps its share.
    next_at: Option<Instant>,
    /// The raw pixels of thumbnails drawn this session, until a save encodes them.
    pub raw: std::collections::HashMap<usize, egui::ColorImage>,
    /// The shot each slot's picture is of, once the page has listed them.
    keys: Vec<String>,
    /// What each thumbnail was drawn under (see `lythos_engine::thumbs::fingerprint`).
    fps: Vec<Option<String>>,
    sent_fp: std::collections::HashMap<usize, String>,
    /// Encoded JPEGs: read from the deck, or made from `raw` at a save.
    jpg: std::collections::HashMap<usize, Vec<u8>>,
}

/// Rest between two shots.
const GAP: Duration = Duration::from_millis(120);

/// How long after the last edit that touched a shot its thumbnail is refreshed.
pub const REFRESH_AFTER: Duration = Duration::from_millis(400);

impl Thumbs {
    /// Start a run over `count` shots, the shots around `first` before the rest so the section
    /// being looked at fills first.
    pub fn start(&mut self, count: usize, first: usize) {
        let gap = self.gap;
        *self = Thumbs {
            gap,
            doc: None,
            page: None,
            images: (0..count).map(|_| None).collect(),
            fps: vec![None; count],
            started: Some(Instant::now()),
            ..Default::default()
        };
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by_key(|&i| if i >= first { i - first } else { count + i });
        self.queue = order.into();
    }

    /// Nothing waits to be drawn until the page has said which shots exist.
    pub fn hold(&mut self) {
        self.queue.clear();
    }

    /// Room for `count` shots, keeping the pictures already here.
    pub fn resize(&mut self, count: usize) {
        self.images.resize_with(count, || None);
        self.fps.resize(count, None);
        // Slides were deleted: nothing may still refer to one that is gone.
        self.queue.retain(|s| *s < count);
        self.stale.retain(|s, _| *s < count);
        self.raw.retain(|s, _| *s < count);
        self.jpg.retain(|s, _| *s < count);
        self.sent_fp.retain(|s, _| *s < count);
        if matches!(&self.pending, Some(Pending::Settling { shot, .. } | Pending::Capturing { shot, .. }) if *shot >= count) {
            self.pending = None;
        }
    }

    /// A thumbnail stored in the deck, still valid: shown at once and not drawn again.
    pub fn seed(&mut self, ctx: &egui::Context, shot: usize, fp: String, jpg_bytes: Vec<u8>) -> bool {
        let Some(img) = decode_jpeg(&jpg_bytes) else { return false };
        let Some(slot) = self.images.get_mut(shot) else { return false };
        *slot = Some(ctx.load_texture(format!("shot-{shot}"), img, egui::TextureOptions::LINEAR));
        if let Some(f) = self.fps.get_mut(shot) {
            *f = Some(fp);
        }
        self.jpg.insert(shot, jpg_bytes);
        self.queue.retain(|s| *s != shot);
        if self.queue.is_empty() && self.finished_after.is_none() {
            self.finished_after = self.started.map(|s| s.elapsed());
        }
        true
    }

    /// Whether the page is needed: something is waiting to be drawn.
    pub fn wants_page(&self) -> bool {
        !self.queue.is_empty() || !self.stale.is_empty() || self.pending.is_some()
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
        let mut cache = lythos_engine::thumbs::ThumbCache::default();
        for i in 0..self.images.len() {
            let fresh = !self.stale.contains_key(&i)
                && !self.queue.contains(&i)
                && !matches!(&self.pending, Some(Pending::Settling { shot, .. } | Pending::Capturing { shot, .. }) if *shot == i);
            if let (true, Some(fp)) = (fresh, self.fps.get(i).cloned().flatten()) {
                if !self.jpg.contains_key(&i)
                    && let Some(img) = self.raw.get(&i)
                    && let Some(bytes) = encode_jpeg(img)
                {
                    self.jpg.insert(i, bytes);
                }
                if let Some(bytes) = self.jpg.get(&i) {
                    cache.fingerprints.push(Some(fp));
                    cache.jpgs.push(Some(bytes.clone()));
                    continue;
                }
            }
            cache.fingerprints.push(None);
            cache.jpgs.push(None);
        }
        cache
    }

    /// The fingerprint a shot's picture was drawn under, if it has one.
    pub fn fingerprint_of(&self, shot: usize) -> Option<String> {
        self.fps.get(shot).cloned().flatten()
    }

    /// The shots are listed as `keys` now. If they were reordered, added or removed, each
    /// picture goes to the slot its shot is in, whether or not it is still up to date.
    pub fn follow(&mut self, keys: &[String]) {
        let before = std::mem::replace(&mut self.keys, keys.to_vec());
        // The first listing only says whose picture each slot holds.
        if before.is_empty() || before == keys {
            return;
        }
        let from: Vec<Option<usize>> = keys.iter().map(|k| before.iter().position(|b| b == k)).collect();
        let images: Vec<_> = from.iter().map(|o| o.and_then(|o| self.images.get(o).cloned().flatten())).collect();
        let fps = from.iter().map(|o| o.and_then(|o| self.fps.get(o).cloned().flatten())).collect();
        let raw = from.iter().enumerate().filter_map(|(n, o)| Some((n, self.raw.get(&(*o)?)?.clone()))).collect();
        let jpg = from.iter().enumerate().filter_map(|(n, o)| Some((n, self.jpg.get(&(*o)?)?.clone()))).collect();
        self.images = images;
        self.fps = fps;
        self.raw = raw;
        self.jpg = jpg;
        // Work in flight named old slots: whatever is not up to date is asked for again.
        self.pending = None;
        self.queue.clear();
        self.sent_fp.clear();
        self.stale.clear();
        let missing: Vec<usize> = (0..self.fps.len()).filter(|&i| self.fps[i].is_none()).collect();
        self.mark_stale(missing);
    }

    /// These shots changed; refresh their thumbnails once edits pause.
    pub fn mark_stale(&mut self, shots: impl IntoIterator<Item = usize>) {
        let now = Instant::now();
        for s in shots {
            if s < self.images.len() {
                self.stale.insert(s, now);
                self.defer_until(now + REFRESH_AFTER);
                if let Some(f) = self.fps.get_mut(s) {
                    *f = None;
                }
                self.raw.remove(&s);
                self.jpg.remove(&s);
            }
        }
    }

    pub fn remaining(&self) -> usize {
        self.queue.len() + usize::from(self.pending.is_some())
    }

    pub fn done(&self) -> usize {
        self.images.iter().filter(|i| i.is_some()).count()
    }

    pub fn on_settled(&mut self, id: u64, stage: &dyn StageHost) {
        let Some(Pending::Settling { id: want, shot, .. }) = &self.pending else { return };
        if *want != id {
            return;
        }
        let shot = *shot;
        let mut generation = 0;
        if let Some(p) = self.page {
            stage.with_frame(p, &mut |f| generation = f.generation);
        }
        self.pending = Some(Pending::Capturing { shot, min_generation: generation + 8 });
    }

    /// Move the run on: ask for the next shot, or take a finished frame. `poster` gives a shot's
    /// poster time. Returns true while the run still has work.
    pub fn advance(&mut self, ctx: &egui::Context, stage: &mut dyn StageHost, info: &dyn Fn(usize) -> (f64, String)) -> bool {
        let Some(page) = self.page else { return false };
        if !self.page_ready {
            return true;
        }
        match &self.pending {
            Some(Pending::Settling { since, shot, .. }) if since.elapsed() > SETTLE_TIMEOUT => {
                self.skipped.push(*shot);
                self.pending = None;
            }
            Some(Pending::Capturing { shot, min_generation }) => {
                let (shot, min) = (*shot, *min_generation);
                let mut image = None;
                stage.with_frame(page, &mut |f| {
                    if f.generation >= min {
                        // Each 2 × 2 block of the frame becomes one pixel.
                        let (w, h) = ((f.w / 2) as usize, (f.h / 2) as usize);
                        let stride = f.w as usize * 4;
                        let mut rgba = Vec::with_capacity(w * h * 4);
                        for y in 0..h {
                            for x in 0..w {
                                let mut acc = [0u32; 3];
                                for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                                    let o = (2 * y + dy) * stride + (2 * x + dx) * 4;
                                    acc[0] += u32::from(f.bgra[o + 2]);
                                    acc[1] += u32::from(f.bgra[o + 1]);
                                    acc[2] += u32::from(f.bgra[o]);
                                }
                                rgba.extend_from_slice(&[(acc[0] / 4) as u8, (acc[1] / 4) as u8, (acc[2] / 4) as u8, 255]);
                            }
                        }
                        image = Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba));
                    }
                });
                if let Some(img) = image {
                    self.raw.insert(shot, img.clone());
                    self.jpg.remove(&shot);
                    let fp = self.sent_fp.remove(&shot);
                    if let Some(slot) = self.fps.get_mut(shot) {
                        *slot = fp;
                    }
                    if let Some(slot) = self.images.get_mut(shot) {
                        *slot = Some(ctx.load_texture(format!("shot-{shot}"), img, egui::TextureOptions::LINEAR));
                    }
                    self.pending = None;
                    self.defer_until(Instant::now() + self.gap.unwrap_or(GAP));
                    if self.awake {
                        stage.set_active(page, false);
                        self.awake = false;
                    }
                    if self.queue.is_empty() && self.finished_after.is_none() {
                        self.finished_after = self.started.map(|s| s.elapsed());
                    }
                }
            }
            _ => {}
        }
        let due: Vec<usize> = self.stale.iter().filter(|(_, t)| t.elapsed() >= REFRESH_AFTER).map(|(s, _)| *s).collect();
        for s in due {
            self.stale.remove(&s);
            if !self.queue.contains(&s) {
                self.queue.push_back(s);
                self.finished_after = self.finished_after.or(Some(Duration::ZERO));
            }
        }
        if let Some(delay) = self.delay(Instant::now()) {
            ctx.request_repaint_after(delay);
            return true;
        }
        if self.pending.is_none()
            && let Some(shot) = self.queue.pop_front()
        {
            if !self.awake {
                stage.set_active(page, true);
                self.awake = true;
            }
            self.next_id += 1;
            let id = self.next_id;
            let (t, fp) = info(shot);
            self.sent_fp.insert(shot, fp);
            stage.send(page, &StageCommand::Settle { id, shot, t }.wire());
            self.pending = Some(Pending::Settling { id, shot, since: Instant::now() });
        }
        if self.queue.is_empty() && self.pending.is_none() && self.finished_after.is_none() {
            self.finished_after = self.started.map(|s| s.elapsed());
        }
        self.remaining() > 0 || !self.stale.is_empty()
    }
}

/// Thumbnails are stored as JPEG: a card preview does not need to be lossless, and a deck holds
/// dozens of them.
const JPEG_QUALITY: u8 = 80;

fn decode_jpeg(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut d = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
    let rgb = d.decode().ok()?;
    let info = d.info()?;
    let (w, h) = (usize::from(info.width), usize::from(info.height));
    (rgb.len() >= w * h * 3).then(|| egui::ColorImage::from_rgb([w, h], &rgb[..w * h * 3]))
}

fn encode_jpeg(img: &egui::ColorImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let rgb: Vec<u8> = img.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    jpeg_encoder::Encoder::new(&mut out, JPEG_QUALITY)
        .encode(&rgb, u16::try_from(img.size[0]).ok()?, u16::try_from(img.size[1]).ok()?, jpeg_encoder::ColorType::Rgb)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn edits_defer_queued_thumbnails_but_let_the_current_shot_finish() {
        let mut t = Thumbs::default();
        t.start(3, 0);
        t.mark_stale([2]);
        let edited = t.stale[&2];
        assert_eq!(t.delay(edited), Some(REFRESH_AFTER));
        t.pending = Some(Pending::Capturing { shot: 0, min_generation: 1 });
        assert_eq!(t.delay(edited), None);
        t.pending = None;
        t.defer_until(edited + GAP);
        assert_eq!(t.delay(edited + GAP), Some(REFRESH_AFTER - GAP));
        assert_eq!(t.delay(edited + REFRESH_AFTER), None);
        assert!(t.wants_page());
    }

    #[test]
    fn deleting_slides_while_pictures_are_in_flight_leaves_no_stale_index() {
        let mut t = Thumbs::default();
        t.start(30, 0);
        t.mark_stale([29, 28]);
        t.pending = Some(Pending::Capturing { shot: 29, min_generation: 0 });
        t.resize(29);
        assert_eq!(t.images.len(), 29);
        assert!(t.pending.is_none());
        assert!(!t.queue.contains(&29) && !t.stale.contains_key(&29));
        // Late answers for a slide that is gone must not panic.
        t.mark_stale([29, 40]);
        assert!(t.fingerprint_of(29).is_none());
    }

    use super::*;

    #[test]
    fn pictures_follow_their_shots_when_the_order_changes() {
        let mut t = Thumbs::default();
        t.start(3, 0);
        t.follow(&["a".into(), "b".into(), "c".into()]);
        // The second picture is out of date: it still travels with its shot, and is redrawn.
        t.fps = vec![Some("fa".into()), None, Some("fc".into())];
        for (i, v) in [1u8, 2, 3].into_iter().enumerate() {
            t.jpg.insert(i, vec![v]);
        }
        t.follow(&["c".into(), "a".into(), "b".into()]);
        assert_eq!([&t.jpg[&0], &t.jpg[&1]], [&vec![3], &vec![1]]);
        assert_eq!(t.fingerprint_of(0).as_deref(), Some("fc"));
        assert_eq!(t.stale.keys().copied().collect::<Vec<_>>(), [2]);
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
