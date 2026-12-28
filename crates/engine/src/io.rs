//! Reading and writing the files a command names by path.
//!
//! Every such read and write goes through this module, so the automation
//! roots ([`crate::file_access`]) are checked in one place. A command module that called
//! `std::fs` itself would bypass them; a test in `file_access` keeps that from happening.

pub(crate) type Stamp = (u64, std::time::SystemTime);

pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
    read_stamped(path).map(|(bytes, _)| bytes)
}

/// Keep the stamp of the file we read, even if the path is replaced while parsing.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn read_stamped(path: &str) -> Result<(Vec<u8>, Option<Stamp>), String> {
    use std::io::Read;
    const LIMIT: u64 = 2 << 30; // 2 GiB
    crate::file_access::check_read(path)?;
    let err = |e: std::io::Error| format!("{path}: {e}");
    // Reject pipes before open, which can block.
    if !std::fs::metadata(path).map_err(err)?.is_file() {
        return Err(format!("{path}: not a regular file"));
    }
    let file = std::fs::File::open(path).map_err(err)?;
    let meta = file.metadata().map_err(err)?;
    if meta.len() > LIMIT {
        return Err(format!("{path}: file size {} exceeds 2 GiB limit", meta.len()));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(LIMIT + 1).read_to_end(&mut bytes).map_err(err)?;
    if bytes.len() as u64 > LIMIT {
        return Err(format!("{path}: file exceeds 2 GiB limit"));
    }
    Ok((bytes, meta.modified().ok().map(|time| (meta.len(), time))))
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn read_stamped(path: &str) -> Result<(Vec<u8>, Option<Stamp>), String> {
    Err(format!("{path}: files are opened through the browser on the web"))
}

/// Check write access, then replace the destination via a temporary sibling.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_file(path: &str, bytes: &[u8]) -> Result<(), String> {
    use crate::file_access;
    file_access::check_write(path)?;
    let target = file_access::resolve(std::path::Path::new(path))?;
    // A sibling of the write root itself would be outside the grant.
    if let Some(dir) = target.parent() {
        file_access::check_write_path(dir)?;
    }
    lythos_archive::write_atomic(&target, bytes).map_err(|e| format!("{path}: {e}"))
}

#[cfg(target_arch = "wasm32")]
pub fn write_file(path: &str, _bytes: &[u8]) -> Result<(), String> {
    Err(format!("{path}: saving to a path is not available in the browser"))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn create_dir_all(path: &str) -> Result<(), String> {
    crate::file_access::check_write(path)?;
    std::fs::create_dir_all(path).map_err(|e| format!("{path}: {e}"))
}

#[cfg(target_arch = "wasm32")]
pub fn create_dir_all(path: &str) -> Result<(), String> {
    Err(format!("{path}: folders are not available in the browser"))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn file_stamp(path: &str) -> Option<Stamp> {
    crate::file_access::check_read(path).ok()?;
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}

#[cfg(target_arch = "wasm32")]
pub fn file_stamp(_path: &str) -> Option<Stamp> {
    None
}

/// Inspect an authorized save destination, even under a write-only grant.
/// A missing file and a failed metadata lookup have different conflict semantics.
pub(crate) fn destination_stamp(path: &std::path::Path) -> std::io::Result<Option<Stamp>> {
    crate::file_access::check_write_path(path).map_err(std::io::Error::other)?;
    match std::fs::metadata(path) {
        Ok(m) => Ok(Some((m.len(), m.modified()?))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The size in bytes of the file at `path`; `None` when it can't be read (or is outside the
/// automation read root, so File › Info doesn't reveal files the agent may not read).
#[cfg(not(target_arch = "wasm32"))]
pub fn file_len(path: &str) -> Option<u64> {
    crate::file_access::check_read(path).ok()?;
    std::fs::metadata(path).ok().map(|m| m.len())
}

#[cfg(target_arch = "wasm32")]
pub fn file_len(_path: &str) -> Option<u64> {
    None
}

pub fn canonical(path: &str) -> String {
    crate::file_access::resolve(std::path::Path::new(path))
        .map_or_else(|_| path.to_owned(), |c| c.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_file_rejects_directory() {
        let dir = std::env::temp_dir();
        let res = read_file(dir.to_str().unwrap());
        assert!(res.is_err());
    }

    #[test]
    fn write_file_preserves_permissions_and_writes_content() {
        let tmp_dir = std::env::temp_dir().join("lythos_io_test");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let test_file = tmp_dir.join("test_write.txt");
        let path_str = test_file.to_str().unwrap();

        assert!(write_file(path_str, b"hello world").is_ok());
        let read = read_file(path_str).unwrap();
        assert_eq!(read, b"hello world");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o640);
            std::fs::set_permissions(&test_file, perms).unwrap();

            assert!(write_file(path_str, b"updated world").is_ok());
            let new_meta = std::fs::metadata(&test_file).unwrap();
            assert_eq!(new_meta.permissions().mode() & 0o777, 0o640);
        }

        let _ = std::fs::remove_file(&test_file);
        let _ = std::fs::remove_dir(&tmp_dir);
    }

    #[test]
    fn write_file_overwrites_file_with_name_near_the_length_limit() {
        let dir = std::env::temp_dir().join("lythos_io_long_name_test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join(format!("{}.lys", "a".repeat(250)));
        std::fs::write(&file, b"old").unwrap();
        let path_str = file.to_str().unwrap();

        write_file(path_str, b"new").unwrap();
        assert_eq!(read_file(path_str).unwrap(), b"new");

        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn write_file_to_the_write_root_itself_creates_no_sibling_outside_it() {
        let base = std::env::temp_dir().join(format!("lythos_io_root_test_{}", std::process::id()));
        let root = base.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let roots = crate::file_access::AutomationRoots::new(&[], std::slice::from_ref(&root)).unwrap().unwrap();
        let res = crate::file_access::confine(Some(&roots), || write_file(root.to_str().unwrap(), b"x"));
        assert!(res.unwrap_err().contains("outside the write root"));
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 1, "only the root is there");
        let _ = std::fs::remove_dir_all(&base);
    }
}
