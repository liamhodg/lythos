//! Exporting what the stage draws: a PDF with a text layer, or one PNG per shot. Each shot is
//! settled at its moment on an Export page (hidden controls, pinned pixel ratio), its frame is
//! read, and the pages are written when the last one is in.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lythos_export::pdf;
use serde_json::json;

use crate::app::LythosApp;
use crate::bridge::TextRun;
use crate::stage::{PageId, PageRole, StageSize};

const SETTLE_TIMEOUT: Duration = Duration::from_secs(20);

enum Pending {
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

struct Captured {
    shot: usize,
    w: u32,
    h: u32,
    rgb: Vec<u8>,
    runs: Vec<TextRun>,
}

pub struct ExportJob {
    /// The deck being exported, which may not be the one in front by the time it finishes.
    uid: u64,
    page: PageId,
    ready: bool,
    dest: PathBuf,
    kind: usize,
    opts: crate::backstage::ExportOpts,
    shots: Vec<usize>,
    next: usize,
    next_id: u64,
    pending: Option<Pending>,
    done: Vec<Captured>,
    /// Shots that did not settle and are missing from the file.
    skipped: Vec<usize>,
    /// What the Export page says while it works and after.
    pub status: String,
    pub finished: bool,
    scale: f64,
    started: Instant,
}

impl LythosApp {
    pub fn export_busy(&self) -> bool {
        self.export.as_ref().is_some_and(|j| !j.finished)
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
        if let Some(d) = self.session.active_mut() {
            let _ = d.sync_models();
        }
        let Some(d) = self.session.active() else { return };
        let o = self.ui.export.clone();
        let cards: Vec<usize> = d.live.shots.iter().map(|s| s.card).collect();
        // A hidden slide is as good as deleted: it is left out unless it is the one asked for.
        let shown: Vec<usize> = (0..cards.len()).filter(|i| !crate::export_job::shot_hidden(d, *i)).collect();
        let shots: Vec<usize> = match o.range {
            2 => vec![d.live.cur],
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
            uid,
            page,
            ready: false,
            dest,
            kind: o.kind,
            opts: o,
            shots,
            next: 0,
            next_id: 0,
            pending: None,
            done: Vec::new(),
            skipped: Vec::new(),
            status: "Starting the export page…".into(),
            finished: false,
            scale,
            started: Instant::now(),
        });
    }

    pub(crate) fn export_ready(&mut self, page: PageId) {
        if let Some(j) = self.export.as_mut().filter(|j| j.page == page) {
            j.ready = true;
            let (controls, progress) = (j.opts.deck_controls, j.opts.deck_controls);
            self.stage.send(page, &json!({ "op": "deck.ui", "controls": controls, "progress": progress, "click": true }));
        }
    }

    pub(crate) fn export_settled(&mut self, page: PageId, id: u64, texts: Vec<TextRun>) {
        let Some(j) = self.export.as_mut().filter(|j| j.page == page) else { return };
        let Some(Pending::Settling { id: want, shot, .. }) = &j.pending else { return };
        if *want != id {
            return;
        }
        let shot = *shot;
        let mut generation = 0;
        self.stage.with_frame(page, &mut |f| generation = f.generation);
        if let Some(j) = self.export.as_mut() {
            let (uid, shot_now) = (j.uid, shot);
            let held = self.session.document(uid).is_some_and(|d| shot_held(d, shot_now));
            if let Some(j) = self.export.as_mut() {
                j.pending =
                    Some(Pending::Capturing { id, shot, min_generation: generation + 2, runs: texts, since: Instant::now(), held, last: None });
            }
        }
    }

    /// Move the export along: settle the next shot, or read a finished frame.
    pub fn export_pump(&mut self, ctx: &egui::Context) {
        let Some(job) = self.export.as_mut() else { return };
        if job.finished {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(30));
        if !job.ready {
            return;
        }
        let page = job.page;
        match &job.pending {
            Some(Pending::Settling { since, shot, .. }) if since.elapsed() > SETTLE_TIMEOUT => {
                job.status = format!("Shot {} did not settle in time and was left out.", shot + 1);
                job.skipped.push(*shot + 1);
                job.pending = None;
            }
            Some(Pending::Capturing { id, shot, min_generation, runs, since, held, last }) => {
                let (id, shot, min, runs, since, held, last) = (*id, *shot, *min_generation, runs.clone(), *since, *held, *last);
                let mut grabbed = None;
                let mut seen = None;
                let delay = std::env::var("LYTHOS_EXPORT_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                let waited = since.elapsed();
                self.stage.with_frame(page, &mut |f| {
                    if f.generation >= min && waited >= Duration::from_millis(delay) && (shows_mark(f.bgra, f.w, id) || waited > MARK_CAP) {
                        let h = frame_hash(f.bgra);
                        seen = Some(h);
                        let steady = last.is_some_and(|(l, at)| l == h && at.elapsed() >= STABLE);
                        if held && !steady && waited < HELD_CAP {
                            return;
                        }
                        let mut rgb = Vec::with_capacity((f.w * f.h * 3) as usize);
                        for px in f.bgra.as_chunks::<4>().0 {
                            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
                        }
                        wipe_mark(&mut rgb, f.w, id);
                        grabbed = Some((f.w, f.h, rgb));
                    }
                });
                if grabbed.is_none() {
                    // Keep the first time this exact picture was seen; a different one starts over.
                    let slot = self.export.as_mut().and_then(|j| match j.pending.as_mut() {
                        Some(Pending::Capturing { last, .. }) => Some(last),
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
                    job.done.push(Captured { shot, w, h, rgb, runs });
                    job.pending = None;
                    job.status = format!("Exported {} of {} shots…", job.done.len(), job.shots.len());
                }
            }
            _ => {}
        }
        let Some(job) = self.export.as_mut() else { return };
        if job.pending.is_none() {
            if let Some(&shot) = job.shots.get(job.next) {
                job.next += 1;
                job.next_id += 1;
                let id = job.next_id;
                let uid = job.uid;
                let mode = job.opts.moment;
                let t = self.session.document(uid).map_or(7.0, |d| moment(d, shot, mode));
                self.stage.send(page, &json!({ "op": "settle", "id": id, "shot": shot, "t": t }));
                if let Some(job) = self.export.as_mut() {
                    job.pending = Some(Pending::Settling { id, shot, since: Instant::now() });
                }
            } else {
                self.finish_export();
            }
        }
    }

    fn finish_export(&mut self) {
        let Some(mut job) = self.export.take() else { return };
        self.stage.close(job.page);
        let doc = self.session.document(job.uid);
        let titles: Vec<Option<String>> = job.done.iter().map(|c| doc.and_then(|d| card_title(d, c.shot))).collect();
        let t_build = Instant::now();
        let result = if job.done.is_empty() {
            Err("no slide could be drawn, so nothing was written".to_owned())
        } else if job.kind == 0 {
            write_pdf(&mut job, &titles)
        } else {
            write_pngs(&job)
        };
        let took = job.started.elapsed().as_secs_f32();
        log::debug!("export: total {took:.1} s (the file took {:.1} s to build)", t_build.elapsed().as_secs_f32());
        let status = match result {
            Ok(n) => {
                let left_out = if job.skipped.is_empty() {
                    String::new()
                } else {
                    format!(
                        " Left out because they did not draw: slide {}.",
                        job.skipped.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
                    )
                };
                format!("Wrote {n} {} to {} in {took:.1} s.{left_out}", if job.kind == 0 { "pages" } else { "images" }, job.dest.display())
            }
            Err(e) => format!("The export failed: {e}"),
        };
        self.toast = Some(crate::toast::Toast::info(status.clone()));
        self.export = Some(ExportJob { status, finished: true, done: Vec::new(), ..job });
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

/// How long a held shot's picture must stay the same before it is taken, and the longest wait.
const STABLE: Duration = Duration::from_millis(150);
const HELD_CAP: Duration = Duration::from_millis(2500);

/// Longest to wait for the frame that shows the page's settle mark before taking what there is.
const MARK_CAP: Duration = Duration::from_millis(3000);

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
        1 => ov.and_then(|o| o.t_max.flatten()).or_else(|| d.live.shots.get(shot).and_then(|s| s.t_max)).unwrap_or(poster.max(12.0)),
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

fn write_pdf(job: &mut ExportJob, titles: &[Option<String>]) -> Result<usize, String> {
    let o = &job.opts;
    let scale = job.scale;
    let pages: Vec<pdf::Page> = job
        .done
        .iter_mut()
        .zip(titles)
        .map(|(c, title)| pdf::Page {
            width: c.w,
            height: c.h,
            rgb: std::mem::take(&mut c.rgb),
            runs: c.runs.iter().map(|r| pdf::Run { text: r.text.clone(), x: r.x * scale, y: r.y * scale, w: r.w * scale, h: r.h * scale }).collect(),
            title: title.clone(),
        })
        .collect();
    let opts = pdf::Options {
        quality: [pdf::Quality::Jpeg(80), pdf::Quality::Jpeg(90), pdf::Quality::Jpeg(95), pdf::Quality::Lossless][o.quality.min(3)],
        page_size: [pdf::PageSize::Stage, pdf::PageSize::A4, pdf::PageSize::Letter][o.page_size.min(2)],
        text_layer: o.text_layer,
        bookmarks: o.bookmarks,
        page_numbers: o.page_numbers,
    };
    let bytes = pdf::build(&pages, &opts);
    lythos_engine::io::write_file(&job.dest.to_string_lossy(), &bytes)?;
    Ok(pages.len())
}

fn write_pngs(job: &ExportJob) -> Result<usize, String> {
    let stem = job.dest.file_stem().map_or_else(|| "shot".to_owned(), |s| s.to_string_lossy().into_owned());
    let dir = job.dest.parent().map_or_else(|| Path::new(".").to_path_buf(), Path::to_path_buf);
    for c in &job.done {
        let path = dir.join(format!("{stem}-{:03}.png", c.shot + 1));
        let mut bytes = Vec::new();
        let mut enc = png::Encoder::new(&mut bytes, c.w, c.h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().and_then(|mut w| w.write_image_data(&c.rgb)).map_err(|e| e.to_string())?;
        lythos_engine::io::write_file(&path.to_string_lossy(), &bytes)?;
    }
    Ok(job.done.len())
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
