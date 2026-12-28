use crate::archive::finish_import;
use crate::{
    Archive, ArchiveError, Entry, MAX_ARCHIVE_BYTES, MAX_MEMBER_BYTES, MAX_MEMBERS, OpenReport, Origin,
    SkipReason, Skipped, validate_path,
};
use bytes::Bytes;
use indexmap::IndexMap;
use std::io::{Read, Write};
use std::path::Path;

const IGNORED_DIRS: [&str; 3] = ["node_modules", ".git", "__MACOSX"];
const IGNORED_FILES: [&str; 2] = [".DS_Store", "Thumbs.db"];

fn ignored(path: &str) -> bool {
    path.split('/').any(|s| IGNORED_DIRS.contains(&s))
        || IGNORED_FILES.contains(&path.rsplit('/').next().unwrap_or(""))
}

fn io_err(what: &str, p: &Path, e: std::io::Error) -> ArchiveError {
    ArchiveError::io(format!("{what} {}", p.display()), e)
}

/// Folder and zip imports have the same limits on the uncompressed contents.
#[derive(Default)]
struct Import {
    entries: IndexMap<String, Entry>,
    report: OpenReport,
    total: u64,
}

impl Import {
    fn folder(&mut self, dir: &Path, prefix: &str) -> Result<(), ArchiveError> {
        let read_error = |e| io_err("Cannot read folder", dir, e);
        let mut entries =
            std::fs::read_dir(dir).map_err(read_error)?.collect::<Result<Vec<_>, _>>().map_err(read_error)?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let Ok(component) = e.file_name().into_string() else {
                self.report
                    .skipped
                    .push(Skipped { path: path.display().to_string(), reason: SkipReason::NotUtf8 });
                continue;
            };
            // Only directory boundaries introduce a separator. A literal backslash is invalid.
            let name = format!("{prefix}{component}");
            if ignored(&name) {
                continue;
            }
            let kind = e.file_type().map_err(|e| io_err("Cannot stat", &path, e))?;
            if kind.is_dir() {
                self.folder(&path, &format!("{name}/"))?;
            } else if kind.is_file() {
                let file = std::fs::File::open(&path).map_err(|e| io_err("Cannot read", &path, e))?;
                let meta = file.metadata().map_err(|e| io_err("Cannot stat", &path, e))?;
                let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                self.read(name, meta.len(), mtime.map_or(0, |d| d.as_secs()), file)?;
            } else {
                let reason = SkipReason::UnsafeType(if kind.is_symlink() { b'2' } else { b'?' });
                self.report.skipped.push(Skipped { path: name, reason });
            }
        }
        Ok(())
    }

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
        reader
            .take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| ArchiveError::io(format!("Cannot read {name}"), e))?;
        if bytes.len() as u64 != size {
            return Err(ArchiveError::BadSize { name });
        }
        let entry = Entry::new(Bytes::from(bytes), mtime, Origin::Original);
        if self.entries.insert(name.clone(), entry).is_some() {
            self.report.duplicates.push(name);
        }
        Ok(())
    }
}

/// Open a folder as a deck. `source` is `None`, so Save asks for a `.lys` path.
pub fn import_folder(dir: &Path) -> Result<(Archive, OpenReport), ArchiveError> {
    let mut import = Import::default();
    import.folder(dir, "")?;
    finish_import(import.entries, import.report)
}

pub fn import_zip(bytes: &[u8]) -> Result<(Archive, OpenReport), ArchiveError> {
    let mut zip =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| ArchiveError::Zip(e.to_string()))?;
    let mut import = Import::default();
    for i in 0..zip.len() {
        let member = zip.by_index(i).map_err(|e| ArchiveError::Zip(e.to_string()))?;
        let name = member.name().map_err(|e| ArchiveError::Zip(e.to_string()))?.into_owned();
        if !member.is_dir() && !ignored(&name) {
            import.read(name, member.size(), 0, member)?;
        }
    }
    finish_import(import.entries, import.report)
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
    // Check all existing destinations before publishing the first member.
    for (path, _) in members() {
        check_destination(dir, path)?;
    }
    std::fs::create_dir_all(dir).map_err(|e| io_err("Cannot create", dir, e))?;
    let staging = stage_members(dir, members().map(|(path, e)| (path, e.bytes.as_ref())))
        .map_err(|e| io_err("Cannot stage folder export in", dir, e))?;
    // Rename over each target rather than truncating a file linked elsewhere.
    for (path, _) in members() {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io_err("Cannot create", parent, e))?;
        }
        std::fs::rename(staging.path().join(path), &target).map_err(|e| io_err("Cannot write", &target, e))?;
    }
    Ok(())
}

/// Materialize a complete tree before publishing any member. Exclusive creation
/// on the destination filesystem detects case and Unicode aliases according to
/// that volume's rules. A failed export or chat unpack drops the partial tree.
pub fn stage_members<'a>(
    parent: &Path,
    members: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> std::io::Result<tempfile::TempDir> {
    use std::io::{Error, ErrorKind};
    let staging = tempfile::Builder::new().prefix(".lythos-stage-").tempdir_in(parent)?;
    let mut directories = std::collections::HashSet::new();
    for (name, bytes) in members {
        validate_path(name).map_err(|why| Error::new(ErrorKind::InvalidInput, why))?;
        let describe = |err: Error| {
            if err.kind() == ErrorKind::AlreadyExists {
                Error::new(
                    err.kind(),
                    format!("Deck path {name:?} conflicts with another member on this filesystem"),
                )
            } else {
                Error::new(err.kind(), format!("Cannot stage {name:?}: {err}"))
            }
        };
        for (slash, _) in name.match_indices('/') {
            let dir = &name[..slash];
            if directories.insert(dir) {
                std::fs::create_dir(staging.path().join(dir)).map_err(describe)?;
            }
        }
        std::fs::File::create_new(staging.path().join(name))
            .and_then(|mut file| file.write_all(bytes))
            .map_err(describe)?;
    }
    Ok(staging)
}

fn check_destination(dir: &Path, member: &str) -> Result<(), ArchiveError> {
    use std::io::{Error, ErrorKind};
    let mut at = dir.to_path_buf();
    let mut parts = Path::new(member).components().peekable();
    while let Some(part) = parts.next() {
        at.push(part);
        let meta = match std::fs::symlink_metadata(&at) {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(e) => return Err(io_err("Cannot inspect", &at, e)),
        };
        if meta.file_type().is_symlink() {
            return Err(ArchiveError::io(
                format!("{} is a link", at.display()),
                Error::new(ErrorKind::InvalidInput, "export does not write through links"),
            ));
        }
        let valid = if parts.peek().is_some() { meta.is_dir() } else { meta.is_file() };
        if !valid {
            return Err(io_err(
                "Cannot export to",
                &at,
                Error::new(ErrorKind::AlreadyExists, "incompatible file type"),
            ));
        }
    }
    Ok(())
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
