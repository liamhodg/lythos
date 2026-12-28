use crate::{ArchiveError, MAX_ARCHIVE_BYTES, MAX_MEMBER_BYTES, MAX_MEMBERS};
use std::ops::Range;

const BLOCK: usize = 512;
pub(crate) const END_BYTES: usize = 2 * BLOCK;

pub(crate) struct RawMember {
    /// The member name; `None` when the bytes are not UTF-8.
    pub name: Option<String>,
    pub lossy_name: String,
    pub typeflag: u8,
    pub data: Range<usize>,
    pub mtime: u64,
}

fn cstr(field: &[u8]) -> &[u8] {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    &field[..end]
}

fn octal(field: &[u8]) -> Option<u64> {
    // GNU base-256 encoding for large values: high bit set on the first byte.
    if field.first().is_some_and(|b| b & 0x80 != 0) {
        let mut v: u64 = u64::from(field[0] & 0x7f);
        for &b in &field[1..] {
            v = v.checked_mul(256)?.checked_add(u64::from(b))?;
        }
        return Some(v);
    }
    let s = std::str::from_utf8(field).ok()?;
    let s = s.trim_matches(|c: char| c == '\0' || c == ' ');
    if s.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(s, 8).ok()
}

fn checksum_ok(h: &[u8]) -> bool {
    let Some(stored) = octal(&h[148..156]) else {
        return false;
    };
    let mut sum: u64 = 0;
    for (i, &b) in h.iter().enumerate() {
        sum += if (148..156).contains(&i) { u64::from(b' ') } else { u64::from(b) };
    }
    sum == stored
}

/// Parse pax records (`<len> <key>=<value>\n`) and return the value of `path` if present.
fn pax_path(data: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0;
    let mut found = None;
    while pos < data.len() {
        let sp = data[pos..].iter().position(|&b| b == b' ')?;
        let len: usize = std::str::from_utf8(&data[pos..pos + sp]).ok()?.parse().ok()?;
        if len == 0 || pos + len > data.len() || len < sp + 2 {
            return None;
        }
        let rec = &data[pos + sp + 1..pos + len - 1];
        if let Some(eq) = rec.iter().position(|&b| b == b'=')
            && &rec[..eq] == b"path"
        {
            found = Some(rec[eq + 1..].to_vec());
        }
        pos += len;
    }
    found
}

pub(crate) fn read_members(bytes: &[u8]) -> Result<Vec<RawMember>, ArchiveError> {
    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        return Err(ArchiveError::Gzip);
    }
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(ArchiveError::ArchiveTooLarge { size: bytes.len() as u64, limit: MAX_ARCHIVE_BYTES });
    }
    if bytes.len() < BLOCK {
        return Err(ArchiveError::NotTar("the file is shorter than one tar block".into()));
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut long_name: Option<Vec<u8>> = None;
    let mut pax_name: Option<Vec<u8>> = None;
    let mut seen_end = false;
    while pos + BLOCK <= bytes.len() {
        let h = &bytes[pos..pos + BLOCK];
        if h.iter().all(|&b| b == 0) {
            seen_end = true;
            break;
        }
        let raw_name = cstr(&h[0..100]);
        let lossy_here = String::from_utf8_lossy(raw_name).into_owned();
        if !checksum_ok(h) {
            if out.is_empty() && long_name.is_none() {
                return Err(ArchiveError::NotTar("the first header has a bad checksum".into()));
            }
            return Err(ArchiveError::BadChecksum { name: lossy_here, offset: pos });
        }
        let size = octal(&h[124..136]).ok_or_else(|| ArchiveError::BadSize { name: lossy_here.clone() })?;
        if size > MAX_MEMBER_BYTES {
            return Err(ArchiveError::MemberTooLarge { name: lossy_here, size, limit: MAX_MEMBER_BYTES });
        }
        let size = size as usize;
        let typeflag = h[156];
        let data_start = pos + BLOCK;
        let data_end = data_start
            .checked_add(size)
            .filter(|&e| e <= bytes.len())
            .ok_or(ArchiveError::Truncated { name: lossy_here.clone(), offset: pos })?;
        let next = data_start + size.div_ceil(BLOCK) * BLOCK;
        let data = &bytes[data_start..data_end];

        match typeflag {
            b'L' => long_name = Some(cstr(data).to_vec()),
            b'x' => pax_name = pax_path(data).or(pax_name),
            b'g' | b'K' => {}
            _ => {
                let name_bytes: Vec<u8> = if let Some(n) = pax_name.take() {
                    n
                } else if let Some(n) = long_name.take() {
                    n
                } else {
                    let mut n = Vec::new();
                    if &h[257..262] == b"ustar" {
                        let prefix = cstr(&h[345..500]);
                        if !prefix.is_empty() {
                            n.extend_from_slice(prefix);
                            n.push(b'/');
                        }
                    }
                    n.extend_from_slice(raw_name);
                    n
                };
                long_name = None;
                let mtime = octal(&h[136..148]).unwrap_or(0);
                let name = String::from_utf8(name_bytes.clone()).ok();
                if out.len() >= MAX_MEMBERS {
                    return Err(ArchiveError::TooManyMembers { limit: MAX_MEMBERS });
                }
                out.push(RawMember {
                    name,
                    lossy_name: String::from_utf8_lossy(&name_bytes).into_owned(),
                    typeflag,
                    data: data_start..data_end,
                    mtime,
                });
            }
        }
        pos = next;
    }
    if !seen_end && pos < bytes.len() {
        return Err(ArchiveError::Truncated { name: "(header)".into(), offset: pos });
    }
    if !seen_end && out.is_empty() {
        return Err(ArchiveError::NotTar("no tar headers found".into()));
    }
    Ok(out)
}

fn put_octal(field: &mut [u8], value: u64) {
    let digits = field.len() - 1;
    let s = format!("{value:0digits$o}");
    let b = s.as_bytes();
    field[..digits].copy_from_slice(&b[b.len() - digits..]);
    field[digits] = 0;
}

fn finish_checksum(h: &mut [u8; BLOCK]) {
    h[148..156].fill(b' ');
    let sum: u64 = h.iter().map(|&b| u64::from(b)).sum();
    let s = format!("{sum:06o}");
    h[148..154].copy_from_slice(s.as_bytes());
    h[154] = 0;
    h[155] = b' ';
}

fn header(name: &[u8], prefix: &[u8], size: u64, mtime: u64, typeflag: u8) -> [u8; BLOCK] {
    let mut h = [0u8; BLOCK];
    h[..name.len()].copy_from_slice(name);
    put_octal(&mut h[100..108], 0o644);
    put_octal(&mut h[108..116], 0);
    put_octal(&mut h[116..124], 0);
    put_octal(&mut h[124..136], size);
    put_octal(&mut h[136..148], mtime);
    h[156] = typeflag;
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[345..345 + prefix.len()].copy_from_slice(prefix);
    finish_checksum(&mut h);
    h
}

/// Split a path into ustar `prefix` and `name` fields, or `None` if it does not fit.
fn split_ustar(path: &[u8]) -> Option<(&[u8], &[u8])> {
    if path.len() <= 100 {
        return Some((&[], path));
    }
    for (i, &b) in path.iter().enumerate().rev() {
        if b == b'/' {
            let (prefix, name) = (&path[..i], &path[i + 1..]);
            if prefix.len() <= 155 && !name.is_empty() && name.len() <= 100 {
                return Some((prefix, name));
            }
        }
    }
    None
}

// A pax length includes its own decimal digits and the trailing newline.
fn pax_len(path: &str) -> usize {
    let content = " path=\n".len() + path.len();
    let mut len = content + 1;
    loop {
        let next = content + len.ilog10() as usize + 1;
        if next == len {
            return len;
        }
        len = next;
    }
}

/// Account for both headers and block padding before accepting a mutation.
pub(crate) fn member_len(path: &str, bytes: usize) -> u64 {
    let record = |n: usize| BLOCK + n.next_multiple_of(BLOCK);
    let pax = if split_ustar(path.as_bytes()).is_none() { record(pax_len(path)) } else { 0 };
    (record(bytes) + pax) as u64
}

fn pad(out: &mut Vec<u8>) {
    let r = out.len() % BLOCK;
    if r != 0 {
        out.resize(out.len() + BLOCK - r, 0);
    }
}

pub(crate) fn write_member(out: &mut Vec<u8>, path: &str, data: &[u8], mtime: u64) {
    let pb = path.as_bytes();
    let (prefix, name) = match split_ustar(pb) {
        Some(p) => p,
        None => {
            let body = format!("{} path={path}\n", pax_len(path));
            let mut pname = b"PaxHeader/".to_vec();
            pname.extend(pb.iter().rev().take(80).rev());
            pname.truncate(100);
            out.extend_from_slice(&header(&pname, &[], body.len() as u64, mtime, b'x'));
            out.extend_from_slice(body.as_bytes());
            pad(out);
            // The real header carries a truncated name; readers take the pax path.
            let cut = &pb[pb.len().saturating_sub(100)..];
            (&[][..], cut)
        }
    };
    out.extend_from_slice(&header(name, prefix, data.len() as u64, mtime, b'0'));
    out.extend_from_slice(data);
    pad(out);
}

pub(crate) fn write_end(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0u8; END_BYTES]);
}
