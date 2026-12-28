//! Cached shot thumbnails depend on page code, stage overrides and the shot’s card text.

use serde::{Deserialize, Serialize};

use crate::{DocState, archive::Bytes};

pub const MANIFEST: &str = ".lythos/thumbs.json";
pub const SCALE: f32 = 0.25;
/// The page draws them at twice that and each 2 × 2 block is averaged into one pixel: a fine
/// grid drawn straight at a quarter size turns to moiré.
pub const RENDER_SCALE: f32 = 0.5;
pub const PREFIX: &str = ".lythos/";

/// Indexed by shot. A cached picture always travels with its fingerprint.
pub type ThumbCache = Vec<Option<(String, Bytes)>>;

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct Manifest {
    pub v: u32,
    pub shots: Vec<Option<Slot>>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Slot {
    pub fp: String,
    pub file: String,
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= u64::from(*b);
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
    // A separator, so ("ab", "c") and ("a", "bc") differ.
    *h ^= 0xff;
    *h = h.wrapping_mul(0x0100_0000_01b3);
}

fn hash_json(h: &mut u64, value: impl Serialize) {
    fnv(h, &serde_json::to_vec(&value).unwrap_or_default());
}

pub fn base_hash(d: &DocState) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv(&mut h, SCALE.to_string().as_bytes());
    fnv(&mut h, b"box-2x2");
    // A script or stylesheet may reference any deck resource. Exclude editor
    // caches and the two structured models, whose per-shot parts are hashed below.
    // The archive memoizes each digest so a video is read once across all shots.
    let mut assets: Vec<_> = d
        .archive
        .iter()
        .map(|(name, _)| name)
        .filter(|name| !name.starts_with(PREFIX) && !matches!(*name, "stage.json" | "text.json"))
        .collect();
    assets.sort_unstable();
    for name in assets {
        fnv(&mut h, name.as_bytes());
        if let Some(digest) = d.archive.content_fingerprint(name) {
            fnv(&mut h, &digest.to_le_bytes());
        }
    }
    // The deck-wide settings. What one shot overrides belongs to that shot alone, so editing a
    // slide leaves every other slide's picture valid.
    if let Some(text) = d.text() {
        hash_json(&mut h, &text.labels);
    }
    if let Some(st) = &d.stage {
        let mut shared = st.clone();
        shared.shots = None;
        shared.order = None;
        hash_json(&mut h, shared);
    }
    h
}

pub fn fingerprint_with(base: u64, d: &DocState, shot: usize) -> String {
    let mut h = base;
    if let Some(s) = d.live.shots.get(shot) {
        fnv(&mut h, s.key.as_bytes());
        fnv(&mut h, s.poster.to_string().as_bytes());
        hash_json(&mut h, d.shot_override(&s.key));
        hash_json(&mut h, d.slide(s.card));
    }
    format!("{h:016x}")
}

pub fn fingerprint(d: &DocState, shot: usize) -> String {
    fingerprint_with(base_hash(d), d, shot)
}

impl crate::Session {
    /// Prefer transient tab previews. Only a save installs thumbnails into an archive.
    pub fn thumbnails(&self, uid: u64) -> Vec<(usize, String, Bytes)> {
        let Some(doc) = self.document(uid) else {
            return Vec::new();
        };
        if let Some(cache) = self.thumbs.get(&uid) {
            return cache
                .iter()
                .enumerate()
                .filter_map(|(i, slot)| {
                    let (fp, jpg) = slot.as_ref()?;
                    Some((i, fp.clone(), jpg.clone()))
                })
                .collect();
        }
        stored(doc)
    }
}

pub fn stored(d: &DocState) -> Vec<(usize, String, Bytes)> {
    let Some(m) = d.archive.get(MANIFEST).and_then(|e| serde_json::from_slice::<Manifest>(&e.bytes).ok()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (i, slot) in m.shots.iter().enumerate() {
        if let Some(slot) = slot
            && let Some(e) = d.archive.get(&format!("{PREFIX}{}", slot.file))
        {
            out.push((i, slot.fp.clone(), e.bytes.clone()));
        }
    }
    out
}

/// Put `cache` into the archive, replacing what was there. Not an edit: no undo step, and the
/// deck is not marked changed by it.
pub fn store(d: &mut DocState, cache: &ThumbCache, now: u64) -> Result<(), crate::EngineError> {
    store_in(&mut d.archive, cache, now)
}

pub(crate) fn store_in(archive: &mut crate::archive::Archive, cache: &ThumbCache, now: u64) -> crate::Result<()> {
    let old: Vec<String> = archive
        .iter()
        .filter(|(p, _)| {
            *p == MANIFEST
                || p.strip_prefix(".lythos/thumb-")
                    .and_then(|s| s.strip_suffix(".jpg"))
                    .is_some_and(|s| s.parse::<usize>().is_ok())
        })
        .map(|(p, _)| p.to_owned())
        .collect();
    for p in old {
        archive.remove(&p);
    }
    let mut m = Manifest { v: 1, shots: Vec::new() };
    for (i, slot) in cache.iter().enumerate() {
        m.shots.push(if let Some((fp, jpg)) = slot {
            let file = format!("thumb-{i}.jpg");
            archive.set(&format!("{PREFIX}{file}"), jpg.clone(), now)?;
            Some(Slot { fp: fp.clone(), file })
        } else {
            None
        });
    }
    if m.shots.iter().any(Option::is_some) {
        archive.set(
            MANIFEST,
            serde_json::to_vec(&m)
                .map_err(|e| crate::EngineError::Internal("thumbnails".into(), e.to_string()))?,
            now,
        )?;
    }
    Ok(())
}
