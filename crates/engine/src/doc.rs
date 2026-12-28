//! Document state, archive/model synchronization and deck-level mutations.

use lythos_archive::{Archive, OpenReport};
use lythos_model::{DeckText, Level, StageData};

use crate::history::{History, HistoryEntry, Snapshot};
use crate::types::{EditContext, EngineError, Live, Request, Result, Selection, Target};

#[derive(Clone, Debug)]
pub struct DocState {
    pub(crate) archive: Archive,
    pub(crate) text: Option<DeckText>,
    pub(crate) stage: Option<StageData>,
    /// A missing stage has neither data nor a diagnostic. Invalid bytes stay in the archive.
    pub(crate) stage_error: Option<String>,
    pub(crate) text_error: Option<String>,
    pub level: Level,
    /// Why the level is lower than the archive allows: the page and `text.json` disagree on the
    /// number of cards.
    pub level_note: Option<String>,
    pub card_check: bool,
    pub report: OpenReport,
    pub selection: Selection,
    pub(crate) history: History,
    pub path: Option<String>,
    /// Imported from a folder, zip or standalone page: Save asks for a `.lys` path.
    pub imported: bool,
    pub(crate) revision: u64,
    pub(crate) saved_revision: u64,
    /// Size and modified time of the file as this deck last read or wrote it, to notice another
    /// program changing it underneath.
    pub(crate) disk_stamp: Option<(u64, std::time::SystemTime)>,
    pub live: Live,
    pub uid: u64,
    pub title: String,
    text_dirty: bool,
    stage_dirty: bool,
}

fn title_span(html: &str) -> Option<(usize, usize)> {
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let from = open + lower[open..].find('>')? + 1;
    let to = from + lower[from..].find("</title")?;
    Some((from, to))
}

/// Page shapes on offer: the name, the page's width and height, and the width of the editor's
/// stage beside its 900 px height.
pub const PAGE_SIZES: [(&str, u32, u32, f64); 3] =
    [("16:9", 1920, 1080, 1600.0), ("16:10", 1728, 1080, 1440.0), ("4:3", 1440, 1080, 1200.0)];

fn size_span(html: &str) -> Option<(usize, usize)> {
    let open = html.find("<div id=\"stage\"")?;
    let tag = &html[open..open + html[open..].find('>')?];
    let from = open + tag.find("data-size=\"")? + "data-size=\"".len();
    Some((from, from + html[from..].find('"')?))
}

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn next_uid() -> u64 {
    NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Clone, Copy, Debug)]
pub struct StageDimensions {
    pub w: f64,
    pub h: f64,
}

impl DocState {
    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    pub fn text(&self) -> Option<&DeckText> {
        self.text.as_ref()
    }

    pub fn stage(&self) -> Option<&StageData> {
        self.stage.as_ref()
    }

    pub fn shot_override(&self, key: &str) -> Option<&lythos_model::ShotOverride> {
        self.stage.as_ref()?.shots.as_ref()?.get(key)
    }

    pub fn current_override(&self) -> Option<&lythos_model::ShotOverride> {
        self.shot_override(&self.live.current()?.key)
    }

    pub fn shown_groups(&self) -> &[String] {
        let Some(shot) = self.live.current() else { return &[] };
        self.shot_override(&shot.key).and_then(|o| o.show.as_deref()).unwrap_or(&shot.show)
    }

    pub fn shot_hidden(&self, key: &str) -> bool {
        self.shot_override(key).and_then(|shot| shot.hidden).unwrap_or(false)
    }

    pub fn visible_shots(&self) -> impl DoubleEndedIterator<Item = (usize, &crate::ShotInfo)> {
        self.live.shots.iter().enumerate().filter(|(_, shot)| !self.shot_hidden(&shot.key))
    }

    pub fn stage_error(&self) -> Option<&str> {
        self.stage_error.as_deref()
    }

    pub fn text_error(&self) -> Option<&str> {
        self.text_error.as_deref()
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn saved_revision(&self) -> u64 {
        self.saved_revision
    }

    pub fn disk_stamp(&self) -> Option<(u64, std::time::SystemTime)> {
        self.disk_stamp
    }

    pub fn context(&self) -> EditContext {
        EditContext { document: self.uid, revision: self.revision }
    }

    /// Return a synchronized copy of the archive without mutating this document.
    pub fn synced_archive(&self) -> Result<Archive> {
        let mut copy = self.clone();
        copy.sync_models()?;
        Ok(copy.archive)
    }

    pub fn set_history_byte_limit(&mut self, limit: u64) {
        self.history.byte_limit = limit;
        self.history.trim(false);
    }

    /// A replay of the same edits must mint the same local IDs even though the
    /// document has a new runtime UID. Each generator also checks existing IDs.
    pub(crate) fn id_seed(&self) -> u64 {
        self.revision.wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }

    pub fn stage_dimensions(&self) -> StageDimensions {
        match self.stage.as_ref().and_then(|stage| stage.stage.as_ref()) {
            Some(size) if size.w >= 100.0 && size.h >= 100.0 => StageDimensions { w: size.w, h: size.h },
            _ => StageDimensions { w: 1600.0, h: 900.0 },
        }
    }

    /// Prefer the stored size, as the renderer may still be showing the previous edit.
    pub fn font_px(&self, slide: usize, block: usize) -> Option<f64> {
        let stored_vw = self
            .block(slide, block)?
            .style_value("fontSize")
            .and_then(|value| value.strip_suffix("vw"))
            .and_then(|number| number.parse::<f64>().ok());
        if let Some(vw) = stored_vw {
            return Some(vw / 100.0 * self.stage_dimensions().w);
        }
        self.live.rects.block(slide, block)?.font_px
    }

    pub fn slide(&self, index: usize) -> Option<&lythos_model::Slide> {
        self.text.as_ref()?.slides.get(index)
    }

    pub fn block(&self, slide: usize, block: usize) -> Option<&lythos_model::Block> {
        self.slide(slide)?.blocks.get(block)
    }

    pub fn new(archive: Archive, report: OpenReport, path: Option<String>, title: String, imported: bool) -> Self {
        let mut d = DocState {
            archive,
            text: None,
            stage: None,
            stage_error: None,
            text_error: None,
            level: Level::PlayOnly,
            level_note: None,
            card_check: true,
            report,
            selection: Selection::default(),
            history: History::default(),
            path,
            imported,
            revision: 1,
            saved_revision: 1,
            disk_stamp: None,
            live: Live::default(),
            uid: next_uid(),
            title,
            text_dirty: false,
            stage_dirty: false,
        };
        d.reparse();
        d
    }

    pub(crate) fn member_str(&self, path: &str) -> Option<&str> {
        std::str::from_utf8(&self.archive.get(path)?.bytes).ok()
    }

    fn archive_level(&self) -> Level {
        Level::from_members(
            self.archive.contains("index.html") && self.text.is_some(),
            self.member_str("app.js"),
            self.archive.contains("src/main.js"),
            self.archive.contains("package.json"),
        )
    }

    pub(crate) fn reparse(&mut self) {
        (self.text, self.text_error) = match self.member_str("text.json").map(DeckText::parse) {
            Some(Ok(text)) => (Some(text), None),
            Some(Err(e)) => (None, Some(e.to_string())),
            None => (None, None),
        };
        (self.stage, self.stage_error) = match self.archive.get("stage.json") {
            None => (None, None),
            Some(entry) => match std::str::from_utf8(&entry.bytes) {
                Err(e) => (None, Some(format!("stage.json is not UTF-8: {e}"))),
                Ok(src) => match StageData::parse(src) {
                    Ok(stage) => (Some(stage), None),
                    Err(e) => (None, Some(e.to_string())),
                },
            },
        };
        self.level = self.archive_level();
        self.level_note = None;
        self.text_dirty = false;
        self.stage_dirty = false;
        self.prune_selection();
        self.apply_card_check();
    }

    pub(crate) fn check_editable(&self) -> std::result::Result<(), String> {
        if self.level == Level::PlayOnly {
            let reason = self.level_note.as_ref().or(self.text_error.as_ref());
            return Err(reason.cloned().unwrap_or_else(|| "this deck is play-only".into()));
        }
        Ok(())
    }

    fn prune_selection(&mut self) {
        let slides = self.text.as_ref().map(|text| &text.slides);
        self.selection.targets.retain(|target| match target {
            Target::Block { slide, block } => {
                slides.and_then(|list| list.get(*slide)).is_some_and(|card| *block < card.blocks.len())
            }
            Target::Card { slide } => slides.is_some_and(|list| *slide < list.len()),
            _ => true,
        });
    }

    pub(crate) fn card_mismatch(&self, shots: &[crate::ShotInfo]) -> Option<(usize, usize)> {
        if !self.card_check {
            return None;
        }
        let slides = self.text.as_ref()?.slides.len();
        let cards = shots.iter().map(|shot| shot.card).max()?.saturating_add(1);
        (cards != slides).then_some((cards, slides))
    }

    pub(crate) fn apply_card_check(&mut self) {
        if self.level_note.take().is_some() {
            self.level = self.archive_level();
        }
        if self.level != Level::PlayOnly
            && let Some((card_count, slide_count)) = self.card_mismatch(&self.live.shots)
        {
            self.level = Level::PlayOnly;
            let slide_suffix = if slide_count == 1 { "" } else { "s" };
            let card_suffix = if card_count == 1 { "" } else { "s" };
            self.level_note = Some(format!(
                "text.json has {slide_count} slide{slide_suffix} but the page shows {card_count} card{card_suffix}"
            ));
        }
    }

    /// Reject a stale listing even if a reorder left the number of cards unchanged.
    /// Every structural command uses both the page's keys and the archive's indices.
    pub(crate) fn check_shot_mapping(&self) -> Result<()> {
        let shots = &self.live.shots;
        if let Some(order) = self.stage.as_ref().and_then(|stage| stage.order.as_ref())
            && order.iter().ne(shots.iter().map(|shot| &shot.key))
        {
            return Err(EngineError::Stale);
        }
        let mut keys = std::collections::HashSet::with_capacity(shots.len());
        let mut cards = 0usize;
        for shot in shots {
            if !keys.insert(&shot.key) {
                return Err(EngineError::Other("The page listed duplicate shot keys.".into()));
            }
            if !shot.same {
                cards += 1;
            }
            if self.card_check && cards.checked_sub(1) != Some(shot.card) {
                return Err(EngineError::Stale);
            }
        }
        if self.card_check && self.text.as_ref().is_none_or(|text| text.slides.len() != cards) {
            return Err(EngineError::Stale);
        }
        Ok(())
    }

    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    pub fn title(&self) -> String {
        let base = self
            .path
            .as_deref()
            .and_then(|p| std::path::Path::new(p).file_stem())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.title.clone());
        if self.imported { format!("{base} (imported)") } else { base }
    }

    pub(crate) fn text_mut(&mut self) -> Result<&mut DeckText> {
        self.text.as_mut().ok_or_else(|| {
            EngineError::Other(
                self.text_error.clone().unwrap_or_else(|| "this deck has no card text (text.json)".into()),
            )
        })
    }

    fn page_html(&self) -> Result<&str> {
        self.member_str("index.html").ok_or_else(|| EngineError::Other("the deck has no UTF-8 index.html".into()))
    }

    pub(crate) fn ensure_runtime(&mut self) -> Result<bool> {
        self.install_runtime(false)
    }

    /// Only an explicit deck.runtime may replace an authored script.
    pub(crate) fn install_runtime(&mut self, upgrade: bool) -> Result<bool> {
        use lythos_model::LoaderPatch;
        let now = now_secs();
        let html = self.page_html()?;
        let patched = match lythos_model::patch_loader(html) {
            LoaderPatch::AlreadyApplied => false,
            LoaderPatch::NotRecognised => return Err(EngineError::Other(
                "This deck's loader is not recognised, so styles, boxes, pictures, notes and scene overrides are off. Plain text edits still work."
                    .into(),
            )),
            LoaderPatch::Applied(page) => {
                self.archive.set("index.html", page.into_bytes(), now)?;
                true
            }
        };
        let runtime = lythos_web::RUNTIME_JS.as_bytes();
        if self.archive.get("lythos.js").is_some_and(|e| !upgrade || e.bytes == runtime) {
            return Ok(patched);
        }
        self.archive.set("lythos.js", runtime.to_vec(), now)?;
        Ok(true)
    }

    pub fn page_title(&self) -> Option<String> {
        let html = self.member_str("index.html")?;
        let (from, to) = title_span(html)?;
        Some(html[from..to].trim().replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
    }

    pub(crate) fn set_page_title(&mut self, title: &str) -> Result<()> {
        let mut html = self.page_html()?.to_owned();
        let text = title.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        match title_span(&html) {
            Some((from, to)) => html.replace_range(from..to, &text),
            None => {
                let lower = html.to_ascii_lowercase();
                let at = lower.find("<head>").map(|i| i + 6).or_else(|| lower.find("<body")).unwrap_or(0);
                html.insert_str(at, &format!("<title>{text}</title>"));
            }
        }
        self.archive.set("index.html", html.into_bytes(), now_secs())?;
        Ok(())
    }

    pub fn page_size(&self) -> Option<usize> {
        let html = self.member_str("index.html")?;
        let (from, to) = size_span(html)?;
        let (width_str, height_str) = html[from..to].split_once('x')?;
        let width = width_str.parse::<u32>().ok()?;
        let height = height_str.parse::<u32>().ok()?;
        PAGE_SIZES.iter().position(|entry| entry.1 == width && entry.2 == height)
    }

    pub(crate) fn set_page_size(&mut self, index: usize) -> Result<()> {
        self.check_stage()?;
        let mut html = self.page_html()?.to_owned();
        let (from, to) = size_span(&html)
            .ok_or_else(|| EngineError::Other("this deck's page size is set by its own files".into()))?;
        let (_, page_w, page_h, stage_w) = PAGE_SIZES[index];
        html.replace_range(from..to, &format!("{page_w}x{page_h}"));
        self.archive.set("index.html", html.into_bytes(), now_secs())?;
        let stage = self.stage_mut()?;
        let extra = stage.stage.take().map(|size| size.extra).unwrap_or_default();
        let custom_size = lythos_model::StageSize { w: stage_w, h: 900.0, extra };
        stage.stage = (index != 0 || !custom_size.extra.is_empty()).then_some(custom_size);
        Ok(())
    }

    pub(crate) fn check_stage(&self) -> Result<()> {
        if let Some(error) = &self.stage_error {
            return Err(EngineError::InvalidStage(error.clone()));
        }
        Ok(())
    }

    /// Only called inside a session edit, which restores both models on failure.
    pub(crate) fn stage_mut(&mut self) -> Result<&mut StageData> {
        self.check_stage()?;
        self.stage_dirty = true;
        Ok(self.stage.get_or_insert_default())
    }

    pub fn has_runtime(&self) -> bool {
        self.archive.contains("lythos.js")
    }

    pub(crate) fn touch_text(&mut self) {
        self.text_dirty = true;
    }

    /// Write the parsed models back into the archive.
    /// An empty `stage.json` is removed.
    pub(crate) fn sync_models(&mut self) -> Result<()> {
        if !self.text_dirty && !self.stage_dirty {
            return Ok(());
        }
        // Publish together, including when a size limit or encoding error rejects the second model.
        let now = now_secs();
        let mut archive = self.archive.clone();
        if self.text_dirty
            && let Some(t) = &self.text
        {
            archive.set("text.json", t.to_json()?.into_bytes(), now)?;
        }
        if self.stage_dirty {
            self.check_stage()?;
            let mut stage = self.stage.clone();
            if let Some(st) = &mut stage {
                st.prune();
            }
            if let Some(st) = stage.as_ref().filter(|st| !st.is_empty()) {
                archive.set("stage.json", st.to_json()?.into_bytes(), now)?;
                self.stage = stage;
            } else {
                archive.remove("stage.json");
                self.stage = None;
            }
        }
        self.archive = archive;
        self.text_dirty = false;
        self.stage_dirty = false;
        Ok(())
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot { archive: self.archive.clone() }
    }

    /// A raw member replacement can define entirely new shots. Only the next
    /// page load can supply their mapping. Ordinary same-length text edits keep it.
    pub(crate) fn listing_source_changed(&self, before: &Archive, cards: Option<usize>) -> bool {
        cards != self.text.as_ref().map(|t| t.slides.len())
            || before.iter().chain(self.archive.iter()).any(|(path, _)| {
                (matches!(path, "stage.json" | "index.html") || path.ends_with(".js") || path.ends_with(".mjs"))
                    && before.get(path).map(|e| &e.bytes) != self.archive.get(path).map(|e| &e.bytes)
            })
    }

    pub(crate) fn swap_history(&mut self, step: &mut HistoryEntry) -> Vec<Request> {
        let before_text = self.text.take();
        let before = &mut step.snapshot;
        std::mem::swap(&mut self.archive, &mut before.archive);
        std::mem::swap(&mut self.archive.source, &mut before.archive.source);
        self.revision += 1;
        std::mem::swap(&mut self.selection, &mut step.selection);
        if let Some(shots) = &mut step.shots {
            shots.swap(&mut self.live);
            self.live.expect_reload();
        }
        step.update_cost(&self.archive);
        self.reparse();
        if step.shots.is_some() && !self.live.shots.is_empty() {
            return vec![Request::Reload, Request::Goto { shot: self.live.cur, travel: false }];
        }
        requests_after(&step.snapshot.archive, before_text.as_ref(), self)
    }
}

fn requests_after(before_archive: &Archive, before_text: Option<&DeckText>, current: &DocState) -> Vec<Request> {
    let removed_or_changed = before_archive
        .iter()
        .filter(|(path, _)| *path != "text.json")
        .any(|(path, entry)| current.archive.get(path).is_none_or(|now| now.bytes != entry.bytes));
    let added = current
        .archive
        .iter()
        .filter(|(path, _)| *path != "text.json")
        .any(|(path, _)| !before_archive.contains(path));
    let (Some(old_text), Some(new_text)) = (before_text, current.text.as_ref()) else {
        return vec![Request::Reload];
    };
    // Label text and other deck-wide entries are read once, when the page loads.
    let requires_reload = removed_or_changed
        || added
        || old_text.slides.len() != new_text.slides.len()
        || old_text.labels != new_text.labels
        || old_text.extra != new_text.extra;
    if requires_reload {
        return vec![Request::Reload];
    }
    old_text
        .slides
        .iter()
        .zip(&new_text.slides)
        .enumerate()
        .filter(|(_, (old_slide, new_slide))| old_slide != new_slide)
        .map(|(slide, _)| Request::Card { slide })
        .collect()
}
