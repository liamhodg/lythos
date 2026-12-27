//! Exporting what the stage draws: a PDF with a text layer, or one PNG per shot. Each shot is
//! settled at its moment on an Export page (hidden controls, pinned pixel ratio), its frame is
//! read, and the pages are written when the last one is in.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lythos_engine::ShotInfo;
use lythos_export::pdf;
use serde_json::json;

use crate::app::LythosApp;
use crate::bridge::{StageCommand, TextRun};
use crate::stage::{PageId, PageRole, StageSize};

const SETTLE_TIMEOUT: Duration = Duration::from_secs(20);

/// A live job has exactly one outstanding operation. Only Ready can start the next shot.
enum Phase {
    Loading {
        expected: Vec<(String, usize)>,
    },
    Ready,
    Encoding {
        since: Instant,
        handle: Worker,
    },
    Settling {
        id: u64,
        shot: usize,
        since: Instant,
    },
    /// The page says it has drawn the shot. A picture is taken once the compositor has delivered
    /// frames since then and, for a shot held still by a freeze, once two looks `STABLE` apart
    /// agree: a held frame must be the same whenever it is taken.
    Capturing {
        id: u64,
        shot: usize,
        min_generation: u64,
        runs: Vec<TextRun>,
        since: Instant,
        held: bool,
        last: Option<(u64, Instant)>,
    },
}

#[derive(Clone)]
struct ShotPlan {
    shot: usize,
    moment: f64,
    held: bool,
    title: Option<String>,
}

type Worker = std::thread::JoinHandle<Result<Option<pdf::EncodedPage>, String>>;

pub struct ExportJob {
    page: PageId,
    phase: Phase,
    dest: PathBuf,
    opts: crate::backstage::ExportOpts,
    shots: Vec<ShotPlan>,
    pages: Vec<pdf::EncodedPage>,
    staging: Option<Arc<tempfile::TempDir>>,
    encoded_bytes: usize,
    peak_rgb: usize,
    completed: usize,
    pub status: String,
    scale: f64,
    started: Instant,
}

impl ExportJob {
    fn poll_worker(&mut self) -> Result<(), String> {
        let Phase::Encoding { since, handle } = &self.phase else { return Ok(()) };
        if !handle.is_finished() {
            return if since.elapsed() > Duration::from_secs(120) { Err("Encoding timed out".into()) } else { Ok(()) };
        }
        let Phase::Encoding { handle, .. } = std::mem::replace(&mut self.phase, Phase::Ready) else { return Ok(()) };
        let shot = self.shots[self.completed].shot + 1;
        let encoded = handle
            .join()
            .map_err(|_| format!("Shot {shot} worker stopped unexpectedly"))?
            .map_err(|e| format!("Shot {shot} could not be encoded. {e}"))?;
        if let Some(page) = encoded {
            self.encoded_bytes += page.image_bytes();
            if self.encoded_bytes > pdf::IMAGE_BUDGET {
                return Err("PDF images exceed 512 MiB. Reduce the resolution or quality.".into());
            }
            self.pages.push(page);
        }
        self.completed += 1;
        self.status = format!("Encoded {} of {} shots…", self.completed, self.shots.len());
        Ok(())
    }

    fn encode(&mut self, w: u32, h: u32, rgb: Vec<u8>, runs: Vec<TextRun>) -> Result<(), String> {
        if !matches!(self.phase, Phase::Ready) {
            return Err("Export worker is busy".into());
        }
        let plan = self.shots.get(self.completed).ok_or("No more shots to encode")?.clone();
        let stage = self.staging.clone();
        let scale = self.scale;
        let quality = options(&self.opts).quality;
        self.peak_rgb = self.peak_rgb.max(rgb.len());
        let worker = std::thread::Builder::new()
            .name("lythos-export".into())
            .spawn(move || {
                if let Some(stage) = stage {
                    let file = std::fs::File::create_new(stage.path().join(plan.shot.to_string())).map_err(|e| e.to_string())?;
                    let mut enc = png::Encoder::new(file, w, h);
                    enc.set_color(png::ColorType::Rgb);
                    enc.set_depth(png::BitDepth::Eight);
                    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
                    writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
                    writer.finish().map_err(|e| e.to_string())?;
                    Ok(None)
                } else {
                    let runs =
                        runs.into_iter().map(|r| pdf::Run { text: r.text, x: r.x * scale, y: r.y * scale, w: r.w * scale, h: r.h * scale }).collect();
                    pdf::encode(&pdf::Page { width: w, height: h, rgb, runs, title: plan.title }, quality).map(Some)
                }
            })
            .map_err(|e| e.to_string())?;
        self.phase = Phase::Encoding { since: Instant::now(), handle: worker };
        Ok(())
    }

    fn publish(&mut self) -> Result<(), String> {
        if self.completed != self.shots.len() || self.completed == 0 {
            return Err("Incomplete export".into());
        }
        if let Some(stage) = self.staging.take() {
            let stage = Arc::try_unwrap(stage).map_err(|_| "PNG worker is still active")?;
            publish_pngs(stage, &self.dest, &self.shots)
        } else {
            let bytes = pdf::assemble(&self.pages, &options(&self.opts))?;
            log::debug!("export: {} compressed bytes, {} PDF bytes", self.encoded_bytes, bytes.len());
            lythos_engine::io::write_file(&self.dest.to_string_lossy(), &bytes)
        }
    }
}

impl LythosApp {
    pub fn export_busy(&self) -> bool {
        self.export.is_some()
    }

    pub fn export_status(&self) -> Option<String> {
        self.export.as_ref().map(|j| j.status.clone()).or_else(|| self.export_note.clone())
    }

    /// Export > PDF or Images: ask where, then start.
    pub fn start_export(&mut self) {
        let kind = self.ui.export.kind;
        let name = self.session.active().map_or_else(|| "deck".to_owned(), |d| d.title());
        let suggested = if kind == 0 { format!("{name}.pdf") } else { format!("{name}.png") };
        let Some(pick) = self.services.pick_save.as_mut() else { return };
        if let Some(path) = pick(&suggested) {
            self.start_export_to(path);
        }
    }

    /// Start exporting to `dest` with the options on the Export page.
    pub fn start_export_to(&mut self, dest: PathBuf) {
        // The page is built from the archive, so it must hold the newest text and stage edits.
        if self.export_busy() {
            return;
        }
        self.export_note = None;
        if !self.commit_burst() {
            return;
        }
        if let Some(d) = self.session.active_mut()
            && let Err(e) = d.sync_models()
        {
            self.toast = Some(crate::toast::Toast::error(format!("Cannot export: {e}")));
            return;
        }
        let Some(d) = self.session.active() else { return };
        let o = self.ui.export.clone();
        let cards: Vec<usize> = d.live.shots.iter().map(|s| s.card).collect();
        // A hidden slide is as good as deleted: it is left out unless it is the one asked for.
        let shown: Vec<usize> = (0..cards.len()).filter(|i| !crate::export_job::shot_hidden(d, *i)).collect();
        let shots: Vec<usize> = match o.range {
            2 if d.live.cur < cards.len() => vec![d.live.cur],
            2 => vec![],
            1 => {
                let mut last = None;
                shown
                    .iter()
                    .copied()
                    .filter(|i| {
                        let first = last != Some(cards[*i]);
                        last = Some(cards[*i]);
                        first
                    })
                    .collect()
            }
            _ => shown,
        };
        if shots.is_empty() {
            self.toast = Some(crate::toast::Toast::error("Every slide is hidden, so there is nothing to export."));
            return;
        }
        let shots = shots
            .into_iter()
            .map(|shot| ShotPlan { shot, moment: moment(d, shot, o.moment), held: shot_held(d, shot), title: card_title(d, shot) })
            .collect();
        let staging = if o.kind == 0 {
            None
        } else {
            match tempfile::Builder::new().prefix(".lythos-export-").tempdir_in(parent_dir(&dest)) {
                Ok(dir) => Some(Arc::new(dir)),
                Err(e) => {
                    self.toast = Some(crate::toast::Toast::error(format!("Cannot stage images: {e}")));
                    return;
                }
            }
        };
        let own = crate::app::stage_size(d);
        let (res_w, _) = crate::backstage::resolution(o.resolution);
        let scale = f64::from(res_w) / f64::from(own.w.max(1));
        let size = StageSize { w: own.w, h: own.h, scale: scale as f32 };
        let (uid, archive) = (d.uid, d.archive.clone());
        let page = match self.stage.open(uid, &archive, PageRole::Export, size) {
            Ok(p) => p,
            Err(e) => {
                self.toast = Some(crate::toast::Toast::error(format!("The export page could not start: {e}")));
                return;
            }
        };
        self.export = Some(ExportJob {
            page,
            phase: Phase::Loading { expected: d.live.shots.iter().map(|s| (s.key.clone(), s.card)).collect() },
            dest,

            opts: o,
            shots,
            pages: Vec::new(),
            staging,
            completed: 0,
            encoded_bytes: 0,
            peak_rgb: 0,
            status: "Starting the export page…".into(),

            scale,
            started: Instant::now(),
        });
    }

    pub(crate) fn export_ready(&mut self, page: PageId, shots: &[ShotInfo]) {
        let Some(j) = self.export.as_mut().filter(|j| j.page == page) else { return };
        let Phase::Loading { expected } = &j.phase else { return };
        // Validate the full order, including hidden and shared cards. A missing shot
        // would otherwise let the player clamp a settle request to a different frame.
        if !expected.iter().map(|(key, card)| (key, *card)).eq(shots.iter().map(|s| (&s.key, s.card))) {
            self.stop_export("Export failed. The page loaded a different shot list. Reload the deck and try again.".into());
            return;
        }
        j.phase = Phase::Ready;
        let controls = j.opts.deck_controls;
        self.stage.send(page, &json!({ "op": "deck.ui", "controls": controls, "progress": controls, "click": true }));
    }

    pub(crate) fn export_settled(&mut self, page: PageId, id: u64, texts: Vec<TextRun>) {
        let Some(j) = self.export.as_mut().filter(|j| j.page == page) else { return };
        let Phase::Settling { id: want, shot, .. } = &j.phase else { return };
        if *want != id {
            return;
        }
        let shot = *shot;
        let mut generation = 0;
        self.stage.with_frame(page, &mut |f| generation = f.generation);
        let held = j.shots[j.completed].held;
        j.phase = Phase::Capturing { id, shot, min_generation: generation.saturating_add(2), runs: texts, since: Instant::now(), held, last: None };
    }

    pub fn cancel_export(&mut self) {
        self.stop_export("Export canceled.".into());
    }

    pub(crate) fn export_error(&mut self, page: PageId, message: &str) {
        if self.export.as_ref().is_some_and(|job| job.page == page) {
            self.stop_export(format!("Export failed: {message}"));
        }
    }

    fn stop_export(&mut self, why: String) {
        if let Some(job) = self.export.take() {
            self.stage.close(job.page);
            self.export_note = Some(why.clone());
            self.toast = Some(crate::toast::Toast::error(why));
        }
    }

    /// Move the export along: settle the next shot, or read a finished frame.
    pub fn export_pump(&mut self, ctx: &egui::Context) {
        let Some(job) = self.export.as_mut() else { return };
        ctx.request_repaint_after(Duration::from_millis(30));
        if matches!(job.phase, Phase::Loading { .. }) {
            if job.started.elapsed() > SETTLE_TIMEOUT {
                self.stop_export("Export page did not load in time.".into());
            }
            return;
        }
        if let Err(e) = job.poll_worker() {
            self.stop_export(format!("Export failed: {e}"));
            return;
        }
        if matches!(job.phase, Phase::Encoding { .. }) {
            return;
        }
        let page = job.page;
        match &job.phase {
            Phase::Settling { since, shot, .. } | Phase::Capturing { since, shot, .. } if since.elapsed() > SETTLE_TIMEOUT => {
                let why = format!("Export failed. Shot {} did not deliver a fresh frame in time.", shot + 1);
                self.stop_export(why);
                return;
            }
            Phase::Capturing { id, shot, min_generation, runs, since, held, last } => {
                let (id, shot, min, runs, since, held, last) = (*id, *shot, *min_generation, runs.clone(), *since, *held, *last);
                let mut grabbed = None;
                let mut seen = None;
                let delay = std::env::var("LYTHOS_EXPORT_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                let waited = since.elapsed();
                self.stage.with_frame(page, &mut |f| {
                    if f.generation >= min
                        && waited >= Duration::from_millis(delay)
                        && shows_mark(f.bgra, f.w, id)
                        && u64::from(f.w) * u64::from(f.h) == (f.bgra.len() / 4) as u64
                        && f.bgra.len().is_multiple_of(4)
                    {
                        let h = frame_hash(f.bgra);
                        seen = Some(h);
                        let steady = last.is_some_and(|(l, at)| l == h && at.elapsed() >= STABLE);
                        if held && !steady {
                            return;
                        }
                        let mut rgb = Vec::with_capacity(f.bgra.len() / 4 * 3);
                        for px in f.bgra.as_chunks::<4>().0 {
                            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
                        }
                        wipe_mark(&mut rgb, f.w, id);
                        grabbed = Some((f.w, f.h, rgb));
                    }
                });
                if grabbed.is_none() {
                    // Keep the first time this exact picture was seen; a different one starts over.
                    let slot = self.export.as_mut().and_then(|j| match &mut j.phase {
                        Phase::Capturing { last, .. } => Some(last),
                        _ => None,
                    });
                    if let (Some(h), Some(last)) = (seen, slot)
                        && last.is_none_or(|(l, _)| l != h)
                    {
                        *last = Some((h, Instant::now()));
                    }
                }
                if let (Some((w, h, rgb)), Some(job)) = (grabbed, self.export.as_mut()) {
                    log::debug!("export: shot {shot} captured {:.2} s into the export", job.started.elapsed().as_secs_f32());
                    job.phase = Phase::Ready;
                    if let Err(e) = job.encode(w, h, rgb, runs) {
                        self.stop_export(format!("Could not encode shot {}: {e}", shot + 1));
                    }
                    return;
                }
            }
            _ => {}
        }
        let Some(job) = self.export.as_mut() else { return };
        if matches!(job.phase, Phase::Ready) {
            if let Some(plan) = job.shots.get(job.completed) {
                let id = job.completed as u64 + 1;
                self.stage.send(page, &StageCommand::Settle { id, shot: plan.shot, t: plan.moment }.wire());
                job.phase = Phase::Settling { id, shot: plan.shot, since: Instant::now() };
            } else {
                self.finish_export();
            }
        }
    }

    fn finish_export(&mut self) {
        let Some(mut job) = self.export.take() else { return };
        self.stage.close(job.page);
        let result = job.publish();
        let took = job.started.elapsed().as_secs_f32();
        log::debug!("export: total {took:.1} s, peak {} owned RGB bytes", job.peak_rgb);
        let failed = result.is_err();
        let status = match result {
            Ok(()) => {
                format!("Wrote {} {} to {} in {took:.1} s.", job.completed, if job.opts.kind == 0 { "pages" } else { "images" }, job.dest.display())
            }
            Err(e) => format!("The export failed: {e}"),
        };
        self.toast = Some(if failed { crate::toast::Toast::error(status.clone()) } else { crate::toast::Toast::info(status.clone()) });
        self.export_note = Some(status);
    }
}

/// A shot the author hid: it is not part of the show, so it is not part of an export either.
pub(crate) fn shot_hidden(d: &lythos_engine::DocState, shot: usize) -> bool {
    let Some(key) = d.live.shots.get(shot).map(|s| &s.key) else { return false };
    d.stage.as_ref().and_then(|s| s.shots.as_ref()).and_then(|m| m.get(key)).and_then(|o| o.hidden).unwrap_or(false)
}

/// The shot to start from: `from` itself, else the next one that is not hidden, else the nearest
/// before it.
pub(crate) fn nearest_visible(d: &lythos_engine::DocState, from: usize) -> usize {
    let n = d.live.shots.len();
    (from..n).chain((0..from.min(n)).rev()).find(|i| !shot_hidden(d, *i)).unwrap_or(from)
}

/// How long a held shot's picture must stay the same before it is taken.
const STABLE: Duration = Duration::from_millis(150);

/// The colour the page paints in the corner for settle `id`.
fn mark_colour(id: u64) -> [u8; 3] {
    [((id * 53) % 251) as u8, (((id / 251) * 53) % 251) as u8, 77]
}

fn near(a: u8, b: u8) -> bool {
    a.abs_diff(b) <= 2
}

/// Whether the frame's corner carries settle `id`'s mark: proof it was drawn after the page
/// finished moving to the shot.
fn shows_mark(bgra: &[u8], w: u32, id: u64) -> bool {
    let c = mark_colour(id);
    let i = ((w as usize) + 1) * 4;
    bgra.get(i + 2).is_some_and(|r| near(*r, c[0])) && near(bgra[i + 1], c[1]) && near(bgra[i], c[2])
}

/// Paint the mark out of the picture with the colour beside it.
fn wipe_mark(rgb: &mut [u8], w: u32, id: u64) {
    let c = mark_colour(id);
    let w = w as usize;
    let at = |x: usize, y: usize| (y * w + x) * 3;
    let is = |rgb: &[u8], x: usize, y: usize| {
        rgb.get(at(x, y) + 2).is_some() && x < w && near(rgb[at(x, y)], c[0]) && near(rgb[at(x, y) + 1], c[1]) && near(rgb[at(x, y) + 2], c[2])
    };
    if !is(rgb, 1, 1) {
        return;
    }
    let mut size = 1;
    while size < 200 && is(rgb, size, 1) && is(rgb, 1, size) {
        size += 1;
    }
    let src = at(size + 1, size + 1);
    if rgb.get(src + 2).is_none() {
        return;
    }
    let fill = [rgb[src], rgb[src + 1], rgb[src + 2]];
    for y in 0..=size {
        for x in 0..=size {
            let i = at(x, y);
            rgb[i..i + 3].copy_from_slice(&fill);
        }
    }
}

/// A cheap fingerprint of a frame: enough to tell whether it changed.
fn frame_hash(bgra: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for px in bgra.as_chunks::<4>().0.iter().step_by(37) {
        h = (h ^ u64::from(u32::from_le_bytes(*px))).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Whether a freeze holds this shot still, so that its picture never changes.
fn shot_held(d: &lythos_engine::DocState, shot: usize) -> bool {
    let key = d.live.shots.get(shot).map(|s| s.key.clone()).unwrap_or_default();
    let ov = d.stage.as_ref().and_then(|s| s.shots.as_ref()).and_then(|m| m.get(&key));
    match ov.and_then(|o| o.t_max) {
        Some(m) => m.is_some(),
        None => d.live.shots.get(shot).is_some_and(|s| s.t_max.is_some()),
    }
}

fn moment(d: &lythos_engine::DocState, shot: usize, mode: usize) -> f64 {
    let key = d.live.shots.get(shot).map(|s| s.key.clone()).unwrap_or_default();
    let ov = d.stage.as_ref().and_then(|s| s.shots.as_ref()).and_then(|m| m.get(&key));
    let poster = ov.and_then(|o| o.poster).or_else(|| d.live.shots.get(shot).map(|s| s.poster)).unwrap_or(7.0);
    match mode {
        1 => ov.and_then(|o| o.t_max).unwrap_or_else(|| d.live.shots.get(shot).and_then(|s| s.t_max)).unwrap_or(poster.max(12.0)),
        2 => 5.0,
        _ => poster,
    }
}

fn card_title(d: &lythos_engine::DocState, shot: usize) -> Option<String> {
    let card = d.live.shots.get(shot)?.card;
    let slide = d.slide(card)?;
    let raw = slide.blocks.iter().find_map(|b| b.title.clone().or_else(|| b.tag.clone()).filter(|t| !crate::cards::plain_text(t).is_empty()))?;
    let mut out = String::new();
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    Some(out.replace("&amp;", "&"))
}

fn options(o: &crate::backstage::ExportOpts) -> pdf::Options {
    pdf::Options {
        quality: [pdf::Quality::Jpeg(80), pdf::Quality::Jpeg(90), pdf::Quality::Jpeg(95), pdf::Quality::Lossless][o.quality.min(3)],
        page_size: [pdf::PageSize::Stage, pdf::PageSize::A4, pdf::PageSize::Letter][o.page_size.min(2)],
        text_layer: o.text_layer,
        bookmarks: o.bookmarks,
        page_numbers: o.page_numbers,
    }
}

fn parent_dir(dest: &Path) -> &Path {
    dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."))
}

/// Publish only after all PNGs are complete. Existing images are moved to the
/// same-filesystem staging directory until the entire batch has succeeded.
fn publish_pngs(stage: tempfile::TempDir, dest: &Path, shots: &[ShotPlan]) -> Result<(), String> {
    let stem = dest.file_stem().unwrap_or_default().to_string_lossy();
    let mut changes = Vec::new();
    let publish = (|| -> std::io::Result<()> {
        for plan in shots {
            let path = parent_dir(dest).join(format!("{stem}-{:03}.png", plan.shot + 1));
            let backup = if path.try_exists()? {
                if !path.symlink_metadata()?.is_file() {
                    return Err(std::io::Error::other(format!("{} is not a regular file", path.display())));
                }
                let old = stage.path().join(format!("original-{}", plan.shot));
                std::fs::rename(&path, &old)?;
                Some(old)
            } else {
                None
            };
            changes.push((path.clone(), backup));
            std::fs::rename(stage.path().join(plan.shot.to_string()), path)?;
        }
        Ok(())
    })();
    if let Err(e) = publish {
        let mut failed = false;
        for (path, backup) in changes.into_iter().rev() {
            if let Some(old) = backup {
                failed |= std::fs::rename(old, path).is_err();
            } else if path.exists() {
                failed |= std::fs::remove_file(path).is_err();
            }
        }
        if failed {
            return Err(format!("{e}. Some originals could not be restored. Check {}", stage.keep().display()));
        }
        return Err(e.to_string());
    }
    Ok(())
}

impl LythosApp {
    /// Export folder, zip or standalone HTML: ask where, then run the engine command.
    pub fn export_archive(&mut self, kind: usize) {
        let name = self.session.active().map_or_else(|| "deck".to_owned(), |d| d.title());
        let (cmd, suggested) = match kind {
            2 => ("export.html", format!("{name}.html")),
            4 => ("export.zip", format!("{name}.zip")),
            _ => ("export.folder", name.clone()),
        };
        let picked = if kind == 3 {
            self.services.pick_folder.as_mut().and_then(|p| p())
        } else {
            self.services.pick_save.as_mut().and_then(|p| p(&suggested))
        };
        let Some(path) = picked else { return };
        let mut p = json!({ "to": path });
        if kind == 3 {
            p["to"] = json!(path.join(&name));
        }
        if let Some(r) = self.run(cmd, p) {
            let msg = format!("Wrote {}.", r["to"].as_str().unwrap_or(""));
            self.export_note = Some(msg.clone());
            self.toast = Some(crate::toast::Toast::info(msg));
        }
    }

    /// Info > Export folder.
    pub fn export_folder(&mut self) {
        self.export_archive(3);
    }

    /// Info > Add file.
    pub fn add_file_with_picker(&mut self) {
        let Some(pick) = self.services.pick_open.as_mut() else { return };
        if let Some(p) = pick() {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.run("archive.add", json!({ "member": name, "from": p }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exporting(dest: &Path) -> LythosApp {
        let mut app = LythosApp::new(Box::new(crate::NullStage::default()), crate::Services::default());
        app.run("file.new", json!({})).unwrap();
        app.run("block.text", json!({"slide":0,"block":0,"html":"Original title"})).unwrap();
        let uid = app.session.doc().unwrap().uid;
        app.session.stage_ready(uid, vec![lythos_engine::ShotInfo { key: "intro".into(), poster: 7.0, ..Default::default() }], 3, vec![]);
        app.ui.export.resolution = 0;
        app.start_export_to(dest.into());
        assert!(app.export_busy());
        app
    }

    #[test]
    fn export_rejects_missing_changed_or_regrouped_shots_before_capture() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("deck.pdf");
        std::fs::write(&dest, b"original").unwrap();
        for shots in [
            vec![],
            vec![ShotInfo { key: "other".into(), ..Default::default() }],
            vec![ShotInfo { key: "intro".into(), card: 1, ..Default::default() }],
        ] {
            let mut app = exporting(&dest);
            let page = app.export.as_ref().unwrap().page;
            app.export_ready(page, &shots);
            assert!(!app.export_busy());
            assert!(app.export_status().unwrap().contains("different shot list"));
            assert_eq!(std::fs::read(&dest).unwrap(), b"original");
        }
    }

    #[test]
    fn only_the_matching_page_and_first_settle_can_advance_export() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = exporting(&dir.path().join("deck.pdf"));
        let page = app.export.as_ref().unwrap().page;
        app.export_settled(page, 1, vec![]);
        assert!(matches!(app.export.as_ref().unwrap().phase, Phase::Loading { .. }));
        app.export_ready(page, &[ShotInfo { key: "intro".into(), ..Default::default() }]);
        app.export_pump(&egui::Context::default());
        app.export_settled(page, 2, vec![]);
        app.export_ready(page, &[ShotInfo { key: "intro".into(), ..Default::default() }]);
        assert!(matches!(app.export.as_ref().unwrap().phase, Phase::Settling { id: 1, .. }));
        app.export_settled(page, 1, words("first"));
        app.export_settled(page, 1, words("late"));
        app.export_ready(page, &[ShotInfo { key: "intro".into(), ..Default::default() }]);
        assert!(matches!(&app.export.as_ref().unwrap().phase, Phase::Capturing { runs,.. } if runs[0].text == "first"));
        app.cancel_export();
        app.export_settled(page, 1, vec![]);
        assert!(!app.export_busy());
    }

    fn drain_worker(job: &mut ExportJob) {
        while matches!(job.phase, Phase::Encoding { .. }) {
            job.poll_worker().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn words(text: &str) -> Vec<TextRun> {
        vec![TextRun { text: text.into(), x: 1., y: 2., w: 8., h: 4. }]
    }

    #[test]
    fn export_stays_on_the_original_revision_through_edits_and_tab_switches() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("deck.pdf");
        let mut app = exporting(&dest);
        app.run("block.text", json!({"slide":0,"block":0,"html":"Changed title"})).unwrap();
        app.run("file.new", json!({})).unwrap();
        app.ui.export.bookmarks = false;
        let job = app.export.as_mut().unwrap();
        job.phase = Phase::Ready;
        job.encode(16, 9, vec![23; 16 * 9 * 3], words("Searchable")).unwrap();
        assert!(job.encode(16, 9, vec![], vec![]).is_err());
        drain_worker(job);
        app.finish_export();
        let bytes = std::fs::read(&dest).unwrap();
        let pdf = String::from_utf8_lossy(&bytes);
        assert!(pdf.contains("/Count 1") && pdf.contains("/Outlines") && pdf.contains("(Searchable)"));
        assert!(pdf.contains("(Original title)") && !pdf.contains("Changed title"));
    }

    #[test]
    fn a_failed_or_canceled_job_never_replaces_existing_output() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("deck.pdf");
        std::fs::write(&dest, b"original").unwrap();
        let mut app = exporting(&dest);
        let ctx = egui::Context::default();
        let expired = Instant::now() - SETTLE_TIMEOUT;
        let mut old = None;
        for case in ["load", "settle", "capture", "encoder", "panic", "cancel", "renderer"] {
            if !app.export_busy() {
                app.start_export_to(dest.clone());
            }
            if let Some(page) = old {
                app.export_ready(page, &[ShotInfo { key: "intro".into(), ..Default::default() }]);
                app.export_settled(page, 1, vec![]);
                app.export_error(page, "late");
            }
            let job = app.export.as_mut().unwrap();
            assert!(matches!(job.phase, Phase::Loading { .. }));
            old = Some(job.page);
            if case != "load" {
                job.phase = Phase::Ready;
            }
            match case {
                "load" => job.started = expired,
                "settle" => job.phase = Phase::Settling { id: 1, shot: 0, since: expired },
                "capture" => job.phase = Phase::Capturing { id: 1, shot: 0, min_generation: 2, runs: vec![], since: expired, held: true, last: None },
                "encoder" => job.encode(16, 9, vec![], vec![]).unwrap(),
                "panic" => job.phase = Phase::Encoding { since: Instant::now(), handle: std::thread::spawn(|| panic!("worker fault")) },
                "cancel" => {
                    job.encode(16, 9, vec![0; 16 * 9 * 3], vec![]).unwrap();
                    app.cancel_export();
                }
                _ => app.export_error(old.unwrap(), "renderer stopped"),
            }
            let start = Instant::now();
            while app.export_busy() && start.elapsed() < Duration::from_secs(3) {
                app.export_pump(&ctx);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(!app.export_busy(), "{case}");
            let status = app.export_status().unwrap();
            assert!(!status.contains("Wrote"), "{case}");
            if matches!(case, "encoder" | "panic") {
                assert!(status.contains("Shot 1"), "{status}");
            }
            assert_eq!(std::fs::read(&dest).unwrap(), b"original", "{case}");
        }
    }

    #[test]
    fn failure_publishing_a_later_png_restores_earlier_destinations() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("deck.png");
        let first = dir.path().join("deck-001.png");
        std::fs::write(&first, b"original").unwrap();
        let stage = tempfile::tempdir_in(dir.path()).unwrap();
        std::fs::write(stage.path().join("0"), b"new").unwrap();
        let shots = [0, 1].map(|shot| ShotPlan { shot, moment: 1., held: false, title: None });
        assert!(publish_pngs(stage, &dest, &shots).is_err());
        assert_eq!(std::fs::read(first).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    #[ignore = "4K encoder and PDF memory benchmark, run alone with --nocapture"]
    fn four_k_memory() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = exporting(&dir.path().join("deck.pdf"));
        let job = app.export.as_mut().unwrap();
        job.phase = Phase::Ready;
        let n = std::env::var("LYTHOS_BENCH_SHOTS").unwrap_or_else(|_| "100".into()).parse::<usize>().unwrap();
        job.shots = (0..n).map(|shot| ShotPlan { shot, moment: 1., held: false, title: Some(format!("Page {shot}")) }).collect();
        let start = Instant::now();
        for i in 0..n {
            job.encode(3840, 2160, vec![i as u8; 3840 * 2160 * 3], words(&format!("Line {i}"))).unwrap();
            drain_worker(job);
        }
        assert_eq!(job.peak_rgb, 24_883_200);
        let bytes = pdf::assemble(&job.pages, &options(&job.opts)).unwrap();
        eprintln!("{n} shots, {} RGB, {} compressed, {} final bytes in {:?}", job.peak_rgb, job.encoded_bytes, bytes.len(), start.elapsed());
        let pdf = String::from_utf8_lossy(&bytes);
        assert!(pdf.contains(&format!("/Count {n}")));
        let mut rest = pdf.as_ref();
        for i in 0..n {
            rest = rest.split_once(&format!("(Line {i})")).unwrap().1;
        }
    }

    #[test]
    fn the_settle_mark_is_recognised_and_wiped_from_the_picture() {
        let (w, h, id) = (40usize, 30usize, 0x0105u64);
        let c = mark_colour(id);
        let mut bgra = vec![200u8; w * h * 4];
        let mut rgb = vec![200u8; w * h * 3];
        assert!(!shows_mark(&bgra, w as u32, id));
        for y in 0..8 {
            for x in 0..8 {
                bgra[(y * w + x) * 4..(y * w + x) * 4 + 3].copy_from_slice(&[c[2], c[1], c[0]]);
                rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&c);
            }
        }
        assert!(shows_mark(&bgra, w as u32, id));
        assert!(!shows_mark(&bgra, w as u32, id + 1), "another settle's mark does not count");
        wipe_mark(&mut rgb, w as u32, id);
        assert!(rgb.iter().all(|v| *v == 200), "the mark leaves no trace");
    }

    #[test]
    fn the_frame_fingerprint_sees_any_change_and_ignores_none() {
        let a = vec![7u8; 4 * 1000];
        let mut b = a.clone();
        assert_eq!(frame_hash(&a), frame_hash(&b));
        b[4 * 37 * 5] = 9;
        assert_ne!(frame_hash(&a), frame_hash(&b));
    }
}
