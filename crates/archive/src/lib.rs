//! `.lys` archives: an uncompressed POSIX ustar tar held entirely in memory.
//!
//! * [`Archive`] is the in-memory structure every command mutates.
//! * [`Archive::from_bytes`] reads a tar with the rules of section 3 and returns an
//!   [`OpenReport`] naming every member it refused.
//! * [`Archive::to_bytes`] and [`Archive::save`] write the deck back, byte for byte for untouched
//!   members, atomically on disk.
//! * [`convert`] imports and exports folders and zips.

mod archive;
pub mod convert;
mod tar;

pub use archive::{Archive, Entry, OpenReport, Origin, SkipReason, Skipped};

/// Largest number of members an archive may hold.
pub const MAX_MEMBERS: usize = 10_000;
/// Largest single member, in bytes (512 MiB).
pub const MAX_MEMBER_BYTES: u64 = 512 * 1024 * 1024;
/// Largest whole archive, in bytes (2 GiB).
pub const MAX_ARCHIVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// The `ustar` magic at byte offset 257 plus a root `index.html`: how a file is recognised as a deck.
pub fn looks_like_deck(bytes: &[u8]) -> bool {
    bytes.len() >= 262 && &bytes[257..262] == b"ustar" && Archive::from_bytes(bytes).is_ok_and(|(a, _)| a.contains("index.html"))
}

/// Check a member path: UTF-8 (already a `&str`), relative,
/// `/` separators, no leading `/` or `./`, no `.` or `..` segment, no backslash, no NUL, not empty.
pub fn validate_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() {
        return Err("the path is empty");
    }
    if path.contains('\0') {
        return Err("the path contains a NUL byte");
    }
    if path.contains('\\') {
        return Err("the path contains a backslash");
    }
    if path.starts_with('/') || matches!(path.as_bytes(), [b'a'..=b'z' | b'A'..=b'Z', b':', ..]) {
        return Err("the path is absolute");
    }
    if path.starts_with("./") {
        return Err("the path starts with ./");
    }
    if path.ends_with('/') {
        return Err("the path names a directory");
    }
    for seg in path.split('/') {
        if seg == "." {
            return Err("the path has a . segment");
        }
        if seg == ".." {
            return Err("the path has a .. segment");
        }
        if seg.is_empty() {
            return Err("the path has an empty segment");
        }
    }
    Ok(())
}

/// Every way opening, converting or saving a deck can fail. Messages name the rule and the member.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("This file is gzip-compressed. A .lys file is a plain tar. Run gunzip on it first.")]
    Gzip,
    #[error("Not a tar archive: {0}")]
    NotTar(String),
    #[error("Bad checksum in the header of member {name:?} (at byte {offset})")]
    BadChecksum { name: String, offset: usize },
    #[error("The archive is truncated in member {name:?} (at byte {offset})")]
    Truncated { name: String, offset: usize },
    #[error("Member {name:?} is {size} bytes, over the {limit}-byte member limit")]
    MemberTooLarge { name: String, size: u64, limit: u64 },
    #[error("The archive holds more than {limit} members")]
    TooManyMembers { limit: usize },
    #[error("The archive is {size} bytes, over the {limit}-byte archive limit")]
    ArchiveTooLarge { size: u64, limit: u64 },
    #[error("Member {name:?} has an invalid size field")]
    BadSize { name: String },
    #[error("Member path {path:?} is rejected: {reason}")]
    BadPath { path: String, reason: &'static str },
    #[error("The archive has no index.html at its root")]
    NoIndex,
    #[error("Zip error: {0}")]
    Zip(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },
}

impl ArchiveError {
    pub(crate) fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io { context: context.into(), source }
    }
}
