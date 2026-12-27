//! AutoRecover: 10 seconds after the last edit, and at most every 60 seconds,
//! the full archive of each unsaved deck is written under the app's data folder. The copy goes
//! on a clean save or close, and is offered on the next launch if it stays.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::DocState;

/// How long after the last edit a copy is written.
pub const QUIET: Duration = Duration::from_secs(10);
/// The least time between two copies of one deck.
pub const SPACING: Duration = Duration::from_secs(60);

/// What a recovery copy says about itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The `.lys` copy.
    pub file: PathBuf,
    /// The deck's name.
    pub title: String,
    /// Where the deck was saved to, if it ever was.
    pub original: Option<String>,
    pub written: u64,
    /// The original file's size and modified time as the deck knew it, so that a recovered deck
    /// can still tell whether another program changed it.
    #[serde(default)]
    pub stamp: Option<(u64, SystemTime)>,
    #[serde(default)]
    identity: Option<String>,
    #[serde(default)]
    generation: u64,
    #[serde(default)]
    pub(crate) bytes: Option<u64>,
}

#[derive(Default, Debug)]
pub struct Status {
    /// Unix time of the latest verified pair, including an adopted one.
    pub last_success: Option<u64>,
    pub error: Option<String>,
}

#[derive(Default)]
struct Track {
    current: Option<Entry>,
    seen: Option<(u64, Instant)>,
    wrote: Option<(u64, Instant)>,
    retry: Option<Instant>,
    status: Status,
}

impl Track {
    fn due(&mut self, d: &DocState, now: Instant) -> bool {
        let revision = d.revision;
        // An earlier save can complete after a backup of newer edits. Keep
        // that backup, then refresh its destination and stamp on the next cycle.
        let changed_destination = self.current.as_ref().is_some_and(|e| e.original != d.path || e.stamp != d.disk_stamp);
        let seen = self.seen.get_or_insert((revision, now));
        if seen.0 != revision {
            *seen = (revision, now);
        }
        self.wrote.is_none_or(|(rev, time)| (rev != revision || changed_destination) && now.duration_since(time) >= SPACING)
            && now.duration_since(seen.1) >= QUIET
            && self.retry.is_none_or(|when| now >= when)
    }

    fn finish(&mut self, revision: u64, now: Instant, result: Result<Entry, String>) -> Result<(), String> {
        match result {
            Ok(entry) => {
                self.status = Status { last_success: Some(entry.written), error: None };
                self.wrote = Some((revision, now));
                self.retry = None;
                if let Some(prev) = self.current.replace(entry) {
                    discard(&prev);
                }
                Ok(())
            }
            Err(e) => {
                self.status.error = Some(e.clone());
                self.retry = Some(now + Duration::from_secs(15));
                Err(e)
            }
        }
    }
}

struct Backup {
    archive: crate::archive::Archive,
    title: String,
    path: Option<String>,
    stamp: Option<(u64, SystemTime)>,
}

impl Backup {
    fn freeze(d: &mut DocState) -> Result<Self, String> {
        d.sync_models().map_err(|e| e.to_string())?;
        Ok(Self { archive: d.archive.clone(), title: d.title(), path: d.path.clone(), stamp: d.disk_stamp })
    }
}

struct BackupJob {
    context: crate::EditContext,
    obsolete: Arc<AtomicBool>,
    worker: std::thread::JoinHandle<Result<BackupReceipt, String>>,
}

/// A clean save or an explicit discard can retire a running job, even after its
/// worker has returned. Ordinary teardown deliberately leaves its pair intact.
struct BackupReceipt {
    entry: Option<Entry>,
    obsolete: Arc<AtomicBool>,
}

impl Drop for BackupReceipt {
    fn drop(&mut self) {
        if self.obsolete.load(Ordering::Acquire)
            && let Some(entry) = self.entry.as_ref()
        {
            discard(entry);
        }
    }
}

#[derive(Default)]
pub struct Recovery {
    /// Where copies go. Headless hosts can leave this unset.
    pub dir: Option<PathBuf>,
    tracks: HashMap<u64, Track>,
    pending: Option<BackupJob>,
}

/// `<app data>/Lythos/recover`: the folder for this platform.
pub fn default_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("LYTHOS_RECOVER_DIR") {
        return Some(PathBuf::from(d));
    }
    #[cfg(not(target_os = "windows"))]
    let home = std::env::var_os("HOME").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = home.map(|h| h.join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home.map(|h| h.join(".local/share")));
    base.map(|b| b.join("Lythos").join("recover"))
}

fn new_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{nanos:x}-{:x}-{:x}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed))
}

impl Recovery {
    pub fn with_default_dir() -> Self {
        Recovery { dir: default_dir(), ..Default::default() }
    }

    pub(crate) fn adopt(&mut self, uid: u64, entry: Entry) {
        let track = self.tracks.entry(uid).or_default();
        track.status.last_success = Some(entry.written);
        track.current = Some(entry);
    }

    pub fn status(&self, uid: u64) -> Option<&Status> {
        self.tracks.get(&uid).map(|t| &t.status)
    }

    pub fn tick(&mut self, docs: &mut [DocState], now: Instant) -> usize {
        self.tick_results(docs, now).iter().filter(|(_, r)| r.is_ok()).count()
    }

    /// Only attempted writes have outcomes. Retain failures across frames and retry after 15s.
    pub fn tick_results(&mut self, docs: &mut [DocState], now: Instant) -> Vec<(u64, Result<(), String>)> {
        let mut out = Vec::new();
        let Some(dir) = self.dir.as_deref() else { return out };
        for d in docs.iter_mut().filter(|d| d.is_dirty()) {
            if self.pending.as_ref().is_some_and(|j| j.context.document.get() == d.uid) {
                continue;
            }
            let t = self.tracks.entry(d.uid).or_default();
            if !t.due(d, now) {
                continue;
            }
            let result = Backup::freeze(d).and_then(|snapshot| publish(dir, &snapshot, t.current.as_ref(), |_| Ok(())));
            out.push((d.uid, t.finish(d.revision, now, result)));
        }
        out
    }

    /// One background writer for all open decks. Keep observing dirty revisions
    /// while it runs, so another deck's quiet period starts at its last edit.
    pub(crate) fn pump(&mut self, docs: &mut [DocState], now: Instant) -> bool {
        if self.pending.as_ref().is_some_and(|j| j.worker.is_finished())
            && let Some(job) = self.pending.take()
        {
            let uid = job.context.document.get();
            let result = job
                .worker
                .join()
                .map_err(|_| "Backup worker stopped unexpectedly".to_string())
                .and_then(|r| r)
                .and_then(|mut receipt| receipt.entry.take().ok_or_else(|| "No backup receipt".to_string()));
            if let Some(t) = self.tracks.get_mut(&uid) {
                let _ = t.finish(job.context.revision.get(), now, result);
            }
        }
        let Some(dir) = self.dir.as_ref() else { return self.pending.is_some() };
        for d in docs.iter_mut().filter(|d| d.is_dirty()) {
            let t = self.tracks.entry(d.uid).or_default();
            if !t.due(d, now) || self.pending.is_some() {
                continue;
            }
            let obsolete = Arc::new(AtomicBool::new(false));
            let canceled = Arc::clone(&obsolete);
            let dest = dir.clone();
            let old = t.current.clone();
            let result = Backup::freeze(d).and_then(|snapshot| {
                std::thread::Builder::new()
                    .name("lythos-backup".into())
                    .spawn(move || {
                        let entry = publish(&dest, &snapshot, old.as_ref(), |_| Ok(()))?;
                        Ok(BackupReceipt { entry: Some(entry), obsolete: canceled })
                    })
                    .map_err(|e| e.to_string())
            });
            match result {
                Ok(worker) => self.pending = Some(BackupJob { context: d.context(), obsolete, worker }),
                Err(error) => {
                    let _ = t.finish(d.revision, now, Err(error));
                }
            }
        }
        self.pending.is_some()
    }

    /// Saving over an adopted generation would delete the just-saved deck on cleanup.
    pub(crate) fn owns_path(&self, target: &str) -> bool {
        let target = crate::io::canonical(target);
        self.tracks.values().filter_map(|t| t.current.as_ref()).any(|e| crate::io::canonical(&e.file.to_string_lossy()) == target)
    }

    /// Called only after a save or explicit discard. Dropping a session preserves its copies.
    pub fn forget(&mut self, uid: u64) {
        if self.pending.as_ref().is_some_and(|j| j.context.document.get() == uid)
            && let Some(job) = self.pending.take()
        {
            job.obsolete.store(true, Ordering::Release);
            // Dropping the handle delivers cleanup to the receipt, even if it
            // finishes later. No blocking join on the UI thread.
        }
        if let Some(entry) = self.tracks.remove(&uid).and_then(|t| t.current) {
            discard(&entry);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    BeforeDeck,
    DeckSaved,
    NoteWritten,
    NotePublished,
    Verified,
}

fn publish(dir: &Path, d: &Backup, previous: Option<&Entry>, check: impl Fn(Step) -> Result<(), String>) -> Result<Entry, String> {
    let err = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(err)?;
    let now = crate::now_secs();
    let token = new_token();
    let file = dir.join(format!("{token}.lys"));
    let tmp = file.with_extension("pending");
    let note = file.with_extension("json");
    check(Step::BeforeDeck)?;
    d.archive.save(&file, now).map_err(|e| e.to_string())?;
    check(Step::DeckSaved)?;
    let entry = Entry {
        bytes: Some(std::fs::metadata(&file).map_err(err)?.len()),
        identity: Some(previous.and_then(|e| e.identity.clone()).unwrap_or(token)),
        generation: previous.map_or(1, |e| e.generation.saturating_add(1)),
        file,
        title: d.title.clone(),
        original: d.path.clone(),
        written: now,
        stamp: d.stamp,
    };
    let mut f = std::fs::File::create_new(&tmp).map_err(err)?;
    f.write_all(&serde_json::to_vec(&entry).map_err(|e| e.to_string())?).map_err(err)?;
    f.sync_all().map_err(err)?;
    drop(f);
    check(Step::NoteWritten)?;
    std::fs::rename(&tmp, &note).map_err(err)?;
    if let Ok(folder) = std::fs::File::open(dir) {
        let _ = folder.sync_all();
    }
    check(Step::NotePublished)?;
    if discover(&note).as_ref() != Some(&entry) {
        return Err(format!("Cannot verify {}", note.display()));
    }
    check(Step::Verified)?;
    Ok(entry)
}

fn discover(note: &Path) -> Option<Entry> {
    let e: Entry = serde_json::from_slice(&std::fs::read(note).ok()?).ok()?;
    if e.file != note.with_extension("lys") || !e.file.is_file() || e.bytes.is_some_and(|n| std::fs::metadata(&e.file).map_or(true, |m| m.len() != n))
    {
        return None;
    }
    let (a, report) = crate::archive::Archive::open(&e.file).ok()?;
    (a.contains("index.html") && report.skipped.is_empty()).then_some(e)
}

/// Only a complete pair is a candidate. Generation breaks ties within a second and
/// survives clock changes. Legacy notes have no identity and remain independent.
pub fn list(dir: &Path) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<_> =
        rd.filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|note| discover(&note.path())).collect();
    out.sort_by_cached_key(|e| std::cmp::Reverse((e.generation, e.written, e.file.clone())));
    let mut seen = std::collections::HashSet::new();
    out.retain(|e| e.identity.as_ref().is_none_or(|id| seen.insert(id.clone())));
    out.sort_by_key(|e| std::cmp::Reverse(e.written));
    out
}

/// Never infer deletion targets from a group ID. Delete only the exact owned pair.
pub fn discard(entry: &Entry) {
    let note = entry.file.with_extension("json");
    let current = std::fs::read(&note).ok().and_then(|b| serde_json::from_slice::<Entry>(&b).ok());
    if current.as_ref() == Some(entry) && std::fs::remove_file(note).is_ok() {
        let _ = std::fs::remove_file(&entry.file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retired_worker_cannot_recreate_a_clean_decks_recovery_offer() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::Session::new();
        s.recovery.dir = Some(dir.path().to_owned());
        s.execute("file.new", &serde_json::json!({})).unwrap();
        s.execute("block.text", &serde_json::json!({"slide":0,"block":0,"html":"old"})).unwrap();
        let uid = s.doc().unwrap().uid;
        let now = Instant::now();
        assert!(!s.pump_recovery(now));
        assert!(s.pump_recovery(now + QUIET));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !s.recovery.pending.as_ref().unwrap().worker.is_finished() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(list(dir.path()).len(), 1);
        s.execute("file.save_as", &serde_json::json!({"path":dir.path().join("saved.lys")})).unwrap();
        assert!(!s.pump_recovery(now + QUIET));
        assert!(s.recovery.status(uid).is_none());
        assert!(list(dir.path()).is_empty());
    }

    #[test]
    fn restart_at_each_publication_boundary_finds_a_complete_deck() {
        for stop in [Step::BeforeDeck, Step::DeckSaved, Step::NoteWritten, Step::NotePublished, Step::Verified] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path();
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let d = s.doc_mut().unwrap();
            let old = publish(dir, &Backup::freeze(d).unwrap(), None, |_| Ok(())).unwrap();
            d.archive.set("edit", vec![1], 0).unwrap();
            let attempt = publish(dir, &Backup::freeze(d).unwrap(), Some(&old), |step| if step == stop { Err("interrupted".into()) } else { Ok(()) });
            assert!(attempt.is_err());
            let offers = list(dir);
            assert_eq!(offers.len(), 1, "{stop:?}");
            let file = &offers[0].file;
            let (a, _) = crate::archive::Archive::open(file).unwrap();
            assert_eq!(a.contains("edit"), matches!(stop, Step::NotePublished | Step::Verified));
            if file != &old.file {
                std::fs::write(file, b"truncated").unwrap();
                assert_eq!(list(dir), vec![old]);
            }
        }
    }
}
