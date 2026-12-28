use crate::tar::{self, RawMember};
use crate::{ArchiveError, MAX_ARCHIVE_BYTES, MAX_MEMBER_BYTES, MAX_MEMBERS, validate_path};
use bytes::Bytes;
use indexmap::IndexMap;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Original,
    Modified,
    Added,
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// Shared, so cloning an entry for undo is cheap.
    pub bytes: Bytes,
    pub mtime: u64,
    pub origin: Origin,
    fingerprint: std::sync::OnceLock<u64>,
}

impl Entry {
    pub(crate) fn new(bytes: Bytes, mtime: u64, origin: Origin) -> Self {
        Self { bytes, mtime, origin, fingerprint: Default::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// Symlink, hard link, device or FIFO.
    UnsafeType(u8),
    BadPath(&'static str),
    NotUtf8,
}

#[derive(Clone, Debug)]
pub struct Skipped {
    pub path: String,
    pub reason: SkipReason,
}

#[derive(Clone, Debug, Default)]
pub struct OpenReport {
    pub skipped: Vec<Skipped>,
    /// The folder stripped because every member shared it and `index.html` was inside.
    pub stripped_wrapper: Option<String>,
    /// Paths that appeared more than once; the last member won.
    pub duplicates: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Archive {
    entries: IndexMap<String, Entry>,
    // Excludes the two end blocks. All writes and imports pass the same size check.
    member_bytes: u64,
    pub source: Option<PathBuf>,
}

const PRIORITY: [&str; 5] = ["index.html", "text.json", "stage.json", "lythos.js", "katex.css"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SaveStep {
    Serialize,
    VerifyMemory,
    Write,
    Sync,
    VerifyDisk,
    Rename,
}

impl Archive {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.entries.contains_key(path)
    }

    pub fn get(&self, path: &str) -> Option<&Entry> {
        self.entries.get(path)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Entry)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn total_bytes(&self) -> u64 {
        self.entries.values().map(|e| e.bytes.len() as u64).sum()
    }

    /// A lazy cache key for immutable member bytes. Replacing a member resets its key.
    pub fn content_fingerprint(&self, path: &str) -> Option<u64> {
        use std::hash::{DefaultHasher, Hasher};
        let entry = self.get(path)?;
        Some(*entry.fingerprint.get_or_init(|| {
            let mut hash = DefaultHasher::new();
            hash.write(&entry.bytes);
            hash.finish()
        }))
    }

    fn check_size(member_bytes: u64) -> Result<(), ArchiveError> {
        let size = member_bytes + tar::END_BYTES as u64;
        if size > MAX_ARCHIVE_BYTES {
            return Err(ArchiveError::ArchiveTooLarge { size, limit: MAX_ARCHIVE_BYTES });
        }
        Ok(())
    }

    /// Whether both archives contain the same member paths with identical bytes.
    pub fn same_contents(&self, other: &Self) -> bool {
        self.entries.len() == other.entries.len()
            && self.entries.iter().all(|(path, entry)| {
                other.entries.get(path).is_some_and(|rhs| {
                    std::ptr::eq(entry.bytes.as_ref(), rhs.bytes.as_ref()) || entry.bytes == rhs.bytes
                })
            })
    }

    /// Insert or replace a member. A member that existed becomes Modified (or stays Added); a new
    /// one is Added. Paths and sizes are validated.
    pub fn set(&mut self, path: &str, bytes: impl Into<Bytes>, mtime: u64) -> Result<(), ArchiveError> {
        validate_path(path).map_err(|reason| ArchiveError::BadPath { path: path.to_owned(), reason })?;
        let bytes = bytes.into();
        if bytes.len() as u64 > MAX_MEMBER_BYTES {
            return Err(ArchiveError::MemberTooLarge {
                name: path.to_owned(),
                size: bytes.len() as u64,
                limit: MAX_MEMBER_BYTES,
            });
        }
        if !self.entries.contains_key(path) && self.entries.len() >= MAX_MEMBERS {
            return Err(ArchiveError::TooManyMembers { limit: MAX_MEMBERS });
        }
        let previous = self.get(path);
        let old = previous.map_or(0, |e| tar::member_len(path, e.bytes.len()));
        let size = self.member_bytes - old + tar::member_len(path, bytes.len());
        Self::check_size(size)?;
        let origin = match previous.map(|e| e.origin) {
            Some(Origin::Added) | None => Origin::Added,
            Some(_) => Origin::Modified,
        };
        self.entries.insert(path.to_owned(), Entry::new(bytes, mtime, origin));
        self.member_bytes = size;
        Ok(())
    }

    pub fn remove(&mut self, path: &str) -> Option<Entry> {
        let removed = self.entries.shift_remove(path)?;
        self.member_bytes -= tar::member_len(path, removed.bytes.len());
        Some(removed)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<(Self, OpenReport), ArchiveError> {
        let raws = tar::read_members(bytes)?;
        let mut report = OpenReport::default();
        let mut entries: IndexMap<String, Entry> = IndexMap::new();
        for RawMember { name, lossy_name, typeflag, data, mtime } in raws {
            match typeflag {
                b'0' | 0 => {}
                b'5' => continue, // directory entries are ignored on read
                other => {
                    report.skipped.push(Skipped { path: lossy_name, reason: SkipReason::UnsafeType(other) });
                    continue;
                }
            }
            let Some(name) = name else {
                report.skipped.push(Skipped { path: lossy_name, reason: SkipReason::NotUtf8 });
                continue;
            };
            if let Err(reason) = validate_path(&name) {
                report.skipped.push(Skipped { path: name, reason: SkipReason::BadPath(reason) });
                continue;
            }
            let entry = Entry::new(Bytes::copy_from_slice(&bytes[data]), mtime, Origin::Original);
            if entries.shift_remove(&name).is_some() {
                report.duplicates.push(name.clone());
            }
            entries.insert(name, entry);
        }
        finish_import(entries, report)
    }

    pub fn open(path: &Path) -> Result<(Self, OpenReport), ArchiveError> {
        let meta =
            std::fs::metadata(path).map_err(|e| ArchiveError::io(format!("Cannot open {}", path.display()), e))?;
        if meta.len() > MAX_ARCHIVE_BYTES {
            return Err(ArchiveError::ArchiveTooLarge { size: meta.len(), limit: MAX_ARCHIVE_BYTES });
        }
        let bytes =
            std::fs::read(path).map_err(|e| ArchiveError::io(format!("Cannot read {}", path.display()), e))?;
        let (mut a, report) = Self::from_bytes(&bytes)?;
        a.source = Some(path.to_owned());
        Ok((a, report))
    }

    /// Serialise the archive. Modified and Added members get `save_time` as mtime;
    /// untouched members keep theirs.
    pub fn to_bytes(&self, save_time: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.member_bytes as usize + tar::END_BYTES);
        let priority = PRIORITY.into_iter().filter_map(|path| self.get(path).map(|entry| (path, entry)));
        let remaining = || self.iter().filter(|(path, _)| !PRIORITY.contains(path));
        let existing = remaining().filter(|(_, entry)| entry.origin != Origin::Added);
        let mut added: Vec<_> = remaining().filter(|(_, entry)| entry.origin == Origin::Added).collect();
        added.sort_unstable_by_key(|(path, _)| *path);
        for (path, e) in priority.chain(existing).chain(added) {
            let mtime = if e.origin == Origin::Original { e.mtime } else { save_time };
            tar::write_member(&mut out, path, &e.bytes, mtime);
        }
        tar::write_end(&mut out);
        debug_assert_eq!(out.len(), self.member_bytes as usize + tar::END_BYTES);
        out
    }

    /// Verify the serialized archive and the on-disk copy before replacing the destination.
    /// A failed save leaves the previous file intact.
    pub fn save(&self, path: &Path, save_time: u64) -> Result<(), ArchiveError> {
        self.save_guarded(path, save_time, |_, _| Ok(()))
    }

    /// As in [Self::save], with a final veto after disk verification. The guard
    /// receives the resolved destination and the verified sibling, in that order.
    /// A refusal removes the sibling and leaves the current destination alone.
    pub fn save_guarded(
        &self,
        path: &Path,
        save_time: u64,
        guard: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    ) -> Result<(), ArchiveError> {
        self.save_checked(path, save_time, |_| Ok(()), guard)
    }

    fn save_checked(
        &self,
        path: &Path,
        save_time: u64,
        check: impl Fn(SaveStep) -> std::io::Result<()>,
        guard: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    ) -> Result<(), ArchiveError> {
        let fail = |what: &str, e: std::io::Error| ArchiveError::io(format!("{what} {}", path.display()), e);
        check(SaveStep::Serialize).map_err(|e| fail("Cannot serialize", e))?;
        let bytes = self.to_bytes(save_time);
        check(SaveStep::VerifyMemory).map_err(|e| fail("Cannot verify", e))?;
        self.verify_bytes(&bytes).map_err(|why| {
            ArchiveError::io(format!("Cannot save {}", path.display()), std::io::Error::other(why))
        })?;
        // A save through a symlink replaces the file it points at, not the link.
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        write_checked(&target, &bytes, &check, |tmp| {
            check(SaveStep::VerifyDisk)?;
            if std::fs::read(tmp)? != bytes {
                return Err(std::io::Error::other(
                    "the file written does not match the deck; nothing was replaced",
                ));
            }
            check(SaveStep::Rename)?;
            guard(&target, tmp)
        })
        .map_err(|e| fail("Cannot save", e))
    }

    fn verify_bytes(&self, bytes: &[u8]) -> Result<(), String> {
        let (back, report) = Self::from_bytes(bytes).map_err(|e| format!("the deck would not read back ({e})"))?;
        if !report.skipped.is_empty() {
            return Err("the deck would not read back (a member was skipped)".into());
        }
        if back.entries.len() != self.entries.len() {
            return Err(format!(
                "the deck would read back with {} members instead of {}",
                back.entries.len(),
                self.entries.len()
            ));
        }
        for (path, e) in &self.entries {
            match back.entries.get(path) {
                Some(b) if b.bytes == e.bytes => {}
                Some(_) => return Err(format!("{path} would read back different")),
                None => return Err(format!("{path} would be missing")),
            }
        }
        Ok(())
    }

    pub fn mark_saved(&mut self, save_time: u64) {
        for e in self.entries.values_mut() {
            if e.origin != Origin::Original {
                e.origin = Origin::Original;
                e.mtime = save_time;
            }
        }
    }
}

pub(crate) fn finish_import(
    mut entries: IndexMap<String, Entry>,
    mut report: OpenReport,
) -> Result<(Archive, OpenReport), ArchiveError> {
    strip_wrapper(&mut entries, &mut report);
    let member_bytes = entries.iter().map(|(name, e)| tar::member_len(name, e.bytes.len())).sum();
    Archive::check_size(member_bytes)?;
    Ok((Archive { entries, member_bytes, source: None }, report))
}

fn strip_wrapper(entries: &mut IndexMap<String, Entry>, report: &mut OpenReport) {
    let Some((top, _)) = entries.keys().next().and_then(|k| k.split_once('/')) else {
        return;
    };
    let prefix = format!("{top}/");
    if !entries.contains_key(&format!("{prefix}index.html")) || !entries.keys().all(|k| k.starts_with(&prefix)) {
        return;
    }
    let top = top.to_owned();
    *entries = std::mem::take(entries).into_iter().map(|(k, v)| (k[prefix.len()..].to_owned(), v)).collect();
    report.stripped_wrapper = Some(top);
}

/// Replace a resolved destination via a synced temporary sibling.
pub fn write_atomic(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_checked(target, bytes, &|_| Ok(()), |_| Ok(()))
}

fn write_checked(
    target: &Path,
    bytes: &[u8],
    check: &impl Fn(SaveStep) -> std::io::Result<()>,
    before_rename: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let dir = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let existing = std::fs::metadata(target).ok();
    if existing.as_ref().is_some_and(|m| m.is_dir()) {
        return Err(std::io::ErrorKind::IsADirectory.into());
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix(".lythos.").suffix(".saving");
    #[cfg(unix)]
    if existing.is_none() {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666)); // subject to umask
    }
    let mut file = builder.tempfile_in(dir)?;
    check(SaveStep::Write)?;
    file.write_all(bytes)?;
    if let Some(m) = existing {
        file.as_file().set_permissions(m.permissions())?;
    }
    check(SaveStep::Sync)?;
    file.as_file().sync_all()?;
    let tmp = file.into_temp_path();
    before_rename(&tmp)?;
    tmp.persist(target).map_err(|e| e.error)?;
    // Make the rename durable where the file system supports it.
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_save_boundary_preserves_the_previous_file() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let dest = dir.path().join("original.lys");
        let mut deck = Archive::new();
        deck.set("index.html", "first", 1)?;
        deck.save(&dest, 1)?;
        let original = std::fs::read(&dest)?;
        deck.set("index.html", "second", 2)?;
        use SaveStep::*;
        for stop in [Serialize, VerifyMemory, Write, Sync, VerifyDisk, Rename] {
            let failed = deck.save_checked(
                &dest,
                2,
                |step| {
                    if step == stop { Err(std::io::Error::other("simulated fault")) } else { Ok(()) }
                },
                |_, _| Ok(()),
            );
            assert!(failed.is_err_and(|e| e.to_string().contains("simulated fault")), "{stop:?}");
            assert_eq!(std::fs::read(&dest)?, original, "{stop:?}");
            assert_eq!(std::fs::read_dir(dir.path())?.count(), 1, "{stop:?}");
        }
        deck.save(&dest, 2)?;
        assert_eq!(std::fs::read(dest)?, deck.to_bytes(2));
        Ok(())
    }
}
