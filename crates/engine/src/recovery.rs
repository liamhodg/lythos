//! AutoRecover: 10 seconds after the last edit, and at most every 60 seconds,
//! the full archive of each unsaved deck is written under the app's data folder. The copy goes
//! on a clean save or close, and is offered on the next launch if it stays.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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
}

#[derive(Default)]
pub struct Recovery {
    /// Where copies go; `None` writes nothing (tests, and hosts that opt out).
    pub dir: Option<PathBuf>,
    seen: HashMap<u64, (u64, Instant)>,
    wrote: HashMap<u64, (u64, Instant)>,
    /// Tells this run's copies from any other's: document numbers start at 1 in every process.
    token: Option<String>,
    /// The copies this run wrote, per document. Nothing else is ever removed by [`Recovery::forget`].
    owned: HashMap<u64, HashSet<PathBuf>>,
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

fn safe(title: &str) -> String {
    title.chars().take(160).map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

fn new_token() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{nanos:x}-{:x}", std::process::id())
}

impl Recovery {
    pub fn with_default_dir() -> Self {
        Recovery { dir: default_dir(), ..Default::default() }
    }

    /// Write a copy of every deck whose edits have been quiet long enough. Returns how many.
    pub fn tick(&mut self, docs: &mut [DocState], now: Instant) -> usize {
        let Some(dir) = self.dir.clone() else { return 0 };
        let mut n = 0;
        for d in docs.iter_mut() {
            if !d.is_dirty() {
                self.seen.remove(&d.uid);
                continue;
            }
            let seen = self.seen.entry(d.uid).or_insert((d.revision, now));
            if seen.0 != d.revision {
                *seen = (d.revision, now);
            }
            let due = self.wrote.get(&d.uid).is_none_or(|&(revision, time)| revision != d.revision && now.duration_since(time) >= SPACING);
            if due && now.duration_since(seen.1) >= QUIET {
                let token = self.token.get_or_insert_with(new_token);
                let copy = dir.join(format!("{token}-{}-{}.lys", d.uid, safe(&d.title())));
                if write(&copy, d).is_err() {
                    continue;
                }
                self.owned.entry(d.uid).or_default().insert(copy);
                self.wrote.insert(d.uid, (d.revision, now));
                n += 1;
            }
        }
        n
    }

    /// A clean save or close: the copy is no longer needed.
    pub fn forget(&mut self, uid: u64) {
        self.seen.remove(&uid);
        self.wrote.remove(&uid);
        for copy in self.owned.remove(&uid).unwrap_or_default() {
            remove_copy(&copy);
        }
    }
}

fn write(lys: &Path, d: &mut DocState) -> Result<(), String> {
    let dir = lys.parent().ok_or("no folder for the copy")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    d.sync_models().map_err(|e| e.to_string())?;
    let title = d.title();
    let now = crate::now_secs();
    let tmp = lys.with_extension("lys.tmp");
    d.archive.save(&tmp, now).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, lys).map_err(|e| e.to_string())?;
    let entry = Entry { file: lys.to_owned(), title, original: d.path.clone(), written: now, stamp: d.disk_stamp };
    std::fs::write(lys.with_extension("json"), serde_json::to_vec(&entry).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// The copies a previous run left behind.
pub fn list(dir: &Path) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<Entry> = rd
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|note| {
            // Discard must only ever remove this note and its neighbouring copy.
            let file = note.path().with_extension("lys");
            let entry: Entry = serde_json::from_slice(&std::fs::read(note.path()).ok()?).ok()?;
            (entry.file == file && file.is_file()).then_some(entry)
        })
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.written));
    out
}

/// Remove a copy and its note.
pub fn discard(entry: &Entry) {
    remove_copy(&entry.file);
}

/// Remove a copy by its `.lys` path, with its note.
pub fn remove_copy(file: &Path) {
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(file.with_extension("json"));
}
