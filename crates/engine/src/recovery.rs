//! AutoRecover: 10 seconds after the last edit (or at most 60 seconds after the first unbacked
//! edit during continuous editing), and at most every 60 seconds, the full archive of each unsaved
//! deck is written under the app's data folder. The copy goes on a clean save or close, and is
//! offered on the next launch if it stays.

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

pub const QUIET: Duration = Duration::from_secs(10);
pub const SPACING: Duration = Duration::from_secs(60);
pub const MAX_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub file: PathBuf,
    pub title: String,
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
    /// Only these copies belong to this edit history. Two sessions can recover the same seed.
    #[serde(default)]
    replaces: Vec<PathBuf>,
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
    /// Verified copies owned by this tab, newest last. Usually just one.
    copies: Vec<Entry>,
    seen: Option<(u64, Instant)>,
    dirty_since: Option<Instant>,
    wrote: Option<(u64, Instant)>,
    retry: Option<Instant>,
    status: Status,
}

impl Track {
    fn due(&mut self, d: &DocState, now: Instant) -> bool {
        let revision = d.revision;
        // An earlier save can complete after a backup of newer edits. Keep
        // that backup, then refresh its destination and stamp on the next cycle.
        let changed_destination =
            self.copies.last().is_some_and(|e| e.original != d.path || e.stamp != d.disk_stamp);
        let seen = self.seen.get_or_insert((revision, now));
        if seen.0 != revision {
            *seen = (revision, now);
        }
        let needs_backup = self.wrote.is_none_or(|(rev, _)| rev != revision) || changed_destination;
        if !needs_backup {
            self.dirty_since = None;
            return false;
        }
        let dirty_since = *self.dirty_since.get_or_insert(now);
        let spacing_ok = self.wrote.is_none_or(|(_, time)| now.duration_since(time) >= SPACING);
        let ready = now.duration_since(seen.1) >= QUIET || now.duration_since(dirty_since) >= MAX_INTERVAL;
        spacing_ok && ready && self.retry.is_none_or(|when| now >= when)
    }

    fn finish(&mut self, revision: u64, now: Instant, result: Result<Entry, String>) -> Result<(), String> {
        match result {
            Ok(entry) => {
                self.status = Status { last_success: Some(entry.written), error: None };
                self.wrote = Some((revision, now));
                self.dirty_since = self.seen.filter(|(rev, _)| *rev != revision).map(|(_, at)| at);
                self.retry = None;
                self.copies = vec![entry];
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
            remove_pair(entry);
        }
    }
}

#[derive(Default)]
pub struct Recovery {
    pub dir: Option<PathBuf>,
    tracks: HashMap<u64, Track>,
    pending: Option<BackupJob>,
}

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
    let base =
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home.map(|h| h.join(".local/share")));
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
        track.copies = predecessors(&entry);
        track.copies.push(entry);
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
            if self.pending.as_ref().is_some_and(|j| j.context.document == d.uid) {
                continue;
            }
            let t = self.tracks.entry(d.uid).or_default();
            if !t.due(d, now) {
                continue;
            }
            let result = Backup::freeze(d).and_then(|snapshot| publish(dir, &snapshot, &t.copies, |_| Ok(())));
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
            let uid = job.context.document;
            let result = job
                .worker
                .join()
                .map_err(|_| "Backup worker stopped unexpectedly".to_string())
                .and_then(|r| r)
                .and_then(|mut receipt| receipt.entry.take().ok_or_else(|| "No backup receipt".to_string()));
            if let Some(t) = self.tracks.get_mut(&uid) {
                let _ = t.finish(job.context.revision, now, result);
            }
        }
        let Some(dir) = self.dir.as_ref() else {
            return self.pending.is_some();
        };
        for d in docs.iter_mut().filter(|d| d.is_dirty()) {
            let t = self.tracks.entry(d.uid).or_default();
            if !t.due(d, now) || self.pending.is_some() {
                continue;
            }
            let obsolete = Arc::new(AtomicBool::new(false));
            let canceled = Arc::clone(&obsolete);
            let dest = dir.clone();
            let old = t.copies.clone();
            let result = Backup::freeze(d).and_then(|snapshot| {
                std::thread::Builder::new()
                    .name("lythos-backup".into())
                    .spawn(move || {
                        let entry = publish(&dest, &snapshot, &old, |_| Ok(()))?;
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
    pub(crate) fn owns_path(&self, target: &Path) -> bool {
        self.tracks
            .values()
            .flat_map(|t| &t.copies)
            .any(|e| crate::file_access::resolve(&e.file).as_deref() == Ok(target))
    }

    pub fn forget(&mut self, uid: u64) {
        if self.pending.as_ref().is_some_and(|j| j.context.document == uid)
            && let Some(job) = self.pending.take()
        {
            job.obsolete.store(true, Ordering::Release);
            // Dropping the handle delivers cleanup to the receipt, even if it
            // finishes later. No blocking join on the UI thread.
        }
        if let Some(track) = self.tracks.remove(&uid) {
            track.copies.iter().for_each(remove_pair);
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

fn publish(
    dir: &Path,
    d: &Backup,
    copies: &[Entry],
    check: impl Fn(Step) -> Result<(), String>,
) -> Result<Entry, String> {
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
    let previous = copies.last();
    let entry = Entry {
        bytes: Some(std::fs::metadata(&file).map_err(err)?.len()),
        identity: Some(previous.and_then(|e| e.identity.clone()).unwrap_or(token)),
        generation: previous.map_or(1, |e| e.generation.saturating_add(1)),
        replaces: copies.iter().map(|e| e.file.clone()).collect(),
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
    if read_note(&note).filter(complete).as_ref() != Some(&entry) {
        return Err(format!("Cannot verify {}", note.display()));
    }
    check(Step::Verified)?;
    // Publication is complete even if the session never collects the worker receipt.
    copies.iter().for_each(remove_pair);
    Ok(entry)
}

fn read_note(note: &Path) -> Option<Entry> {
    let e: Entry = serde_json::from_slice(&std::fs::read(note).ok()?).ok()?;
    (e.file == note.with_extension("lys")).then_some(e)
}

fn notes(dir: &Path) -> impl Iterator<Item = Entry> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|path| path.extension().is_some_and(|x| x == "json") && !path.is_symlink())
        .filter_map(|path| read_note(&path))
}

fn complete(e: &Entry) -> bool {
    if !e.file.is_file()
        || e.file.is_symlink()
        || e.bytes.is_some_and(|n| std::fs::metadata(&e.file).map_or(true, |m| m.len() != n))
    {
        return false;
    }
    crate::archive::Archive::open(&e.file).is_ok_and(|(a, r)| a.contains("index.html") && r.skipped.is_empty())
}

/// Only a complete replacement hides an older copy. Keep independent branches
/// and legacy copies without explicit replacement information visible.
pub fn list(dir: &Path) -> Vec<Entry> {
    let mut out: Vec<_> = notes(dir).filter(complete).collect();
    let replaced: std::collections::HashSet<_> = out.iter().flat_map(|e| &e.replaces).cloned().collect();
    out.retain(|e| !replaced.contains(&e.file));
    out.sort_by_cached_key(|e| std::cmp::Reverse((e.written, e.generation, e.file.clone())));
    out
}

/// A crash can leave an earlier pair behind. Capture the exact pairs when
/// the offer is accepted so later cleanup cannot claim any newly written files.
fn predecessors(entry: &Entry) -> Vec<Entry> {
    let Some(dir) = entry.file.parent() else { return vec![] };
    if entry.replaces.is_empty() || read_note(&entry.file.with_extension("json")).as_ref() != Some(entry) {
        return vec![];
    }
    notes(dir)
        .filter(|e| {
            e.identity == entry.identity && e.generation < entry.generation && entry.replaces.contains(&e.file)
        })
        .filter(complete)
        .collect()
}

pub fn discard(entry: &Entry) {
    predecessors(entry).iter().for_each(remove_pair);
    remove_pair(entry);
}

/// Only remove an exact pair, never a path derived from the group identity.
fn remove_pair(entry: &Entry) {
    let note = entry.file.with_extension("json");
    if read_note(&note).as_ref() == Some(entry) && std::fs::remove_file(note).is_ok() {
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
        let start = Instant::now();
        s.recovery_tick(start);
        assert_eq!(s.recovery_tick(start + QUIET), 1);
        let old = list(dir.path()).remove(0);
        s.execute("block.text", &serde_json::json!({"slide":0,"block":0,"html":"new"})).unwrap();
        let now = start + QUIET + SPACING;
        assert!(!s.pump_recovery(now));
        assert!(s.pump_recovery(now + QUIET));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !s.recovery.pending.as_ref().unwrap().worker.is_finished() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(list(dir.path()).len(), 1);
        assert!(!old.file.exists(), "the worker retired the old pair before receipt collection");
        s.execute("file.save_as", &serde_json::json!({"path":dir.path().join("saved.lys")})).unwrap();
        assert!(!s.pump_recovery(now + QUIET));
        assert!(s.recovery.status(uid).is_none());
        assert!(list(dir.path()).is_empty());
    }

    #[test]
    fn saving_after_restart_retires_overlapping_generations_only_for_that_deck() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut s = crate::Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        let snapshot = Backup::freeze(s.doc_mut().unwrap()).unwrap();
        let unrelated = publish(dir, &snapshot, &[], |_| Ok(())).unwrap();
        let old = publish(dir, &snapshot, &[], |_| Ok(())).unwrap();
        // The process stopped after publishing the new note but before retiring the old pair.
        publish(dir, &snapshot, std::slice::from_ref(&old), |step| {
            if step == Step::Verified { Err("interrupted".into()) } else { Ok(()) }
        })
        .unwrap_err();
        drop(s);
        let latest = list(dir).into_iter().find(|e| e.identity == old.identity).unwrap();
        assert_ne!(latest.file, old.file);
        assert!(old.file.exists());
        let mut next = crate::Session::new();
        next.recovery.dir = Some(dir.to_owned());
        next.execute("file.recover", &serde_json::json!({"file":latest.file})).unwrap();
        let overwrite = serde_json::json!({"path":old.file,"overwrite":true});
        assert!(next.execute("file.save_as", &overwrite).is_err());
        assert!(old.file.exists());
        next.execute("file.save_as", &serde_json::json!({"path":dir.join("saved.lys")})).unwrap();
        assert_eq!(list(dir), vec![unrelated]);
    }

    #[test]
    fn restart_at_each_publication_boundary_finds_a_complete_deck() {
        for stop in [Step::BeforeDeck, Step::DeckSaved, Step::NoteWritten, Step::NotePublished, Step::Verified] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path();
            let mut s = crate::Session::new();
            s.execute("file.new", &serde_json::json!({})).unwrap();
            let d = s.doc_mut().unwrap();
            let old = publish(dir, &Backup::freeze(d).unwrap(), &[], |_| Ok(())).unwrap();
            d.archive.set("edit", vec![1], 0).unwrap();
            let attempt = publish(dir, &Backup::freeze(d).unwrap(), std::slice::from_ref(&old), |step| {
                if step == stop { Err("interrupted".into()) } else { Ok(()) }
            });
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
