//! Import and export of other containers (zip, folder, HTML).

use crate::archive::finish_import;
use crate::{Archive, ArchiveError, Entry, MAX_ARCHIVE_BYTES, MAX_MEMBER_BYTES, MAX_MEMBERS, OpenReport, Origin, SkipReason, Skipped, validate_path};
use bytes::Bytes;
use indexmap::IndexMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Names skipped on folder and zip import.
const IGNORED_DIRS: [&str; 3] = ["node_modules", ".git", "__MACOSX"];
const IGNORED_FILES: [&str; 2] = [".DS_Store", "Thumbs.db"];

fn ignored(path: &str) -> bool {
    path.split('/').any(|s| IGNORED_DIRS.contains(&s)) || IGNORED_FILES.contains(&path.rsplit('/').next().unwrap_or(""))
}

fn io_err(what: &str, p: &Path, e: std::io::Error) -> ArchiveError {
    ArchiveError::io(format!("{what} {}", p.display()), e)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>, report: &mut OpenReport) -> Result<(), ArchiveError> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| io_err("Cannot read folder", dir, e))?
        .collect::<Result<_, _>>()
        .map_err(|e| io_err("Cannot read folder", dir, e))?;
    names.sort_by_key(|e| e.file_name());
    for e in names {
        let p = e.path();
        let rel = p.strip_prefix(root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        if ignored(&rel) {
            continue;
        }
        let ft = e.file_type().map_err(|e| io_err("Cannot stat", &p, e))?;
        if ft.is_symlink() {
            report.skipped.push(Skipped { path: rel, reason: SkipReason::UnsafeType(b'2') });
        } else if ft.is_dir() {
            walk(root, &p, out, report)?;
        } else if ft.is_file() {
            out.push((rel, p));
        }
    }
    Ok(())
}

/// Folder and zip imports have the same limits on the uncompressed contents.
#[derive(Default)]
struct Import {
    entries: IndexMap<String, Entry>,
    report: OpenReport,
    total: u64,
}

impl Import {
    fn read(&mut self, name: String, size: u64, mtime: u64, reader: impl Read) -> Result<(), ArchiveError> {
        if let Err(reason) = validate_path(&name) {
            self.report.skipped.push(Skipped { path: name, reason: SkipReason::BadPath(reason) });
            return Ok(());
        }
        if size > MAX_MEMBER_BYTES {
            return Err(ArchiveError::MemberTooLarge { name, size, limit: MAX_MEMBER_BYTES });
        }
        if self.entries.len() >= MAX_MEMBERS {
            return Err(ArchiveError::TooManyMembers { limit: MAX_MEMBERS });
        }
        self.total += size;
        if self.total > MAX_ARCHIVE_BYTES {
            return Err(ArchiveError::ArchiveTooLarge { size: self.total, limit: MAX_ARCHIVE_BYTES });
        }
        let mut bytes = Vec::with_capacity(size as usize);
        reader.take(size + 1).read_to_end(&mut bytes).map_err(|e| ArchiveError::io(format!("Cannot read {name}"), e))?;
        if bytes.len() as u64 != size {
            return Err(ArchiveError::BadSize { name });
        }
        self.entries.insert(name, Entry { bytes: Bytes::from(bytes), mtime, origin: Origin::Original });
        Ok(())
    }
}

/// Open a folder as a deck. `source` is `None`, so Save asks for a `.lys` path.
pub fn import_folder(dir: &Path) -> Result<(Archive, OpenReport), ArchiveError> {
    let mut import = Import::default();
    let mut files = Vec::new();
    walk(dir, dir, &mut files, &mut import.report)?;
    for (name, path) in files {
        let file = std::fs::File::open(&path).map_err(|e| io_err("Cannot read", &path, e))?;
        let meta = file.metadata().map_err(|e| io_err("Cannot stat", &path, e))?;
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        import.read(name, meta.len(), mtime, file)?;
    }
    Ok(finish_import(import.entries, import.report))
}

/// Open a zip as a deck.
pub fn import_zip(bytes: &[u8]) -> Result<(Archive, OpenReport), ArchiveError> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| ArchiveError::Zip(e.to_string()))?;
    let mut import = Import::default();
    for i in 0..zip.len() {
        let member = zip.by_index(i).map_err(|e| ArchiveError::Zip(e.to_string()))?;
        if !member.is_dir() && !ignored(member.name()) {
            import.read(member.name().to_owned(), member.size(), 0, member)?;
        }
    }
    Ok(finish_import(import.entries, import.report))
}

/// Write every member under `dir`. Refuses a non-empty folder unless `confirmed`. Member paths
/// are re-checked before anything is written.
pub fn export_folder(a: &Archive, dir: &Path, confirmed: bool) -> Result<(), ArchiveError> {
    if dir.exists() {
        let non_empty = std::fs::read_dir(dir).map_err(|e| io_err("Cannot read folder", dir, e))?.next().is_some();
        if non_empty && !confirmed {
            return Err(ArchiveError::io(
                format!("{} is not empty", dir.display()),
                std::io::Error::new(std::io::ErrorKind::AlreadyExists, "confirm to write into a non-empty folder"),
            ));
        }
    }
    for (path, _) in a.iter() {
        validate_path(path).map_err(|reason| ArchiveError::BadPath { path: path.to_owned(), reason })?;
    }
    let members = || a.iter().filter(|(p, _)| !p.starts_with(".lythos/"));
    // A link already in the folder would carry the write somewhere else.
    for (path, _) in members() {
        refuse_links(dir, path)?;
    }
    for (path, e) in members() {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_err("Cannot create", parent, e))?;
        }
        replace_file(&target, &e.bytes).map_err(|e| io_err("Cannot write", &target, e))?;
    }
    Ok(())
}

/// Refuse `member` if any step of it below `dir` is a symbolic link.
fn refuse_links(dir: &Path, member: &str) -> Result<(), ArchiveError> {
    let mut at = dir.to_path_buf();
    for part in Path::new(member).components() {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(ArchiveError::io(
                format!("{} is a link", at.display()),
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "export does not write through links"),
            ));
        }
    }
    Ok(())
}

/// Write beside `target` and rename over it, so a file that is also linked elsewhere (a hard link)
/// keeps its contents there.
fn replace_file(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = target.with_file_name(format!(".lythos-export.{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let result = file.write_all(bytes).and_then(|()| {
        drop(file);
        std::fs::rename(&tmp, target)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Deflate zip with a wrapper folder named `wrapper`.
pub fn export_zip(a: &Archive, wrapper: &str) -> Result<Vec<u8>, ArchiveError> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (path, e) in a.iter().filter(|(p, _)| !p.starts_with(".lythos/")) {
        w.start_file(format!("{wrapper}/{path}"), opts).map_err(|e| ArchiveError::Zip(e.to_string()))?;
        w.write_all(&e.bytes).map_err(|e| ArchiveError::io("Cannot zip", e))?;
    }
    Ok(w.finish().map_err(|e| ArchiveError::Zip(e.to_string()))?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_enforce_the_total_budget_and_declared_member_size() {
        let mut import = Import { total: MAX_ARCHIVE_BYTES - 1, ..Default::default() };
        assert!(matches!(import.read("a".into(), 2, 0, &b"ab"[..]), Err(ArchiveError::ArchiveTooLarge { .. })));
        assert!(matches!(Import::default().read("a".into(), 1, 0, &b"ab"[..]), Err(ArchiveError::BadSize { .. })));
    }
}
