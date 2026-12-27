//! Thumbnails kept inside the deck (`.lythos/thumbs.json` and `.lythos/thumb-N.jpg`), so a deck
//! opens with its card previews already there and only shots that changed are drawn again. A
//! thumbnail is used only while its fingerprint still matches: the deck's page code, `stage.json`
//! and the shot's own card text.

use serde::{Deserialize, Serialize};

use crate::DocState;

pub const MANIFEST: &str = ".lythos/thumbs.json";
/// Thumbnails are drawn at this fraction of the stage (400 × 225 for a 1600 × 900 stage).
pub const SCALE: f32 = 0.25;
/// The page draws them at twice that and each 2 × 2 block is averaged into one pixel: a fine
/// grid drawn straight at a quarter size turns to moiré.
pub const RENDER_SCALE: f32 = 0.5;
pub const PREFIX: &str = ".lythos/";

/// What the interface hands over for a save: per shot, the fingerprint it was drawn under and the
/// PNG, or nothing while the shot is out of date.
#[derive(Clone, Debug, Default)]
pub struct ThumbCache {
    pub fingerprints: Vec<Option<String>>,
    pub jpgs: Vec<Option<Vec<u8>>>,
}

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

/// What every shot shares: the page's code and the deck-wide parts of `stage.json`. Worked out
/// once per pass, since it covers every script in the file.
pub fn base_hash(d: &DocState) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv(&mut h, SCALE.to_string().as_bytes());
    fnv(&mut h, b"box-2x2");
    const CORE: [&str; 4] = ["index.html", "app.js", "lythos.js", "fonts.css"];
    for member in CORE {
        if let Some(e) = d.archive.get(member) {
            fnv(&mut h, &e.bytes);
        }
    }
    // A deck built from modules draws with every script in the file, not only `app.js`.
    let mut scripts: Vec<(&str, &[u8])> =
        d.archive.iter().filter(|(n, _)| n.ends_with(".js") && !n.starts_with("src/") && !CORE.contains(n)).map(|(n, e)| (n, &e.bytes[..])).collect();
    scripts.sort_unstable_by_key(|(n, _)| *n);
    for (n, b) in scripts {
        fnv(&mut h, n.as_bytes());
        fnv(&mut h, b);
    }
    // The deck-wide settings. What one shot overrides belongs to that shot alone, so editing a
    // slide leaves every other slide's picture valid.
    if let Some(st) = &d.stage {
        let mut shared = st.clone();
        shared.shots = None;
        shared.order = None;
        fnv(&mut h, serde_json::to_string(&shared).unwrap_or_default().as_bytes());
    }
    h
}

/// Everything that decides how `shot` looks, as a short hex string.
pub fn fingerprint_with(base: u64, d: &DocState, shot: usize) -> String {
    let mut h = base;
    if let Some(s) = d.live.shots.get(shot) {
        fnv(&mut h, s.key.as_bytes());
        fnv(&mut h, s.poster.to_string().as_bytes());
        let over = d.stage.as_ref().and_then(|st| st.shots.as_ref()).and_then(|m| m.get(&s.key));
        fnv(&mut h, serde_json::to_string(&over).unwrap_or_default().as_bytes());
        let slide = d.slide(s.card);
        fnv(&mut h, serde_json::to_string(&slide).unwrap_or_default().as_bytes());
    }
    format!("{h:016x}")
}

pub fn fingerprint(d: &DocState, shot: usize) -> String {
    fingerprint_with(base_hash(d), d, shot)
}

impl crate::Session {
    /// Prefer transient tab previews. Only a save installs thumbnails into an archive.
    pub fn thumbnails(&self, uid: u64) -> Vec<(usize, String, Vec<u8>)> {
        let Some(doc) = self.document(uid) else { return Vec::new() };
        if let Some(cache) = self.thumbs.get(&uid) {
            return cache
                .fingerprints
                .iter()
                .zip(&cache.jpgs)
                .enumerate()
                .filter_map(|(i, (fp, jpg))| Some((i, fp.clone()?, jpg.clone()?)))
                .collect();
        }
        stored(doc)
    }
}

/// The thumbnails a deck carries: `(shot, fingerprint, jpeg)` for each readable slot.
pub fn stored(d: &DocState) -> Vec<(usize, String, Vec<u8>)> {
    let Some(m) = d.archive.get(MANIFEST).and_then(|e| serde_json::from_slice::<Manifest>(&e.bytes).ok()) else { return Vec::new() };
    let mut out = Vec::new();
    for (i, slot) in m.shots.iter().enumerate() {
        if let Some(slot) = slot
            && let Some(e) = d.archive.get(&format!("{PREFIX}{}", slot.file))
        {
            out.push((i, slot.fp.clone(), e.bytes.to_vec()));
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
            *p == MANIFEST || p.strip_prefix(".lythos/thumb-").and_then(|s| s.strip_suffix(".jpg")).is_some_and(|s| s.parse::<usize>().is_ok())
        })
        .map(|(p, _)| p.to_owned())
        .collect();
    for p in old {
        archive.remove(&p);
    }
    let mut m = Manifest { v: 1, shots: Vec::new() };
    for (i, fp) in cache.fingerprints.iter().enumerate() {
        let jpg = cache.jpgs.get(i).and_then(Option::as_ref);
        match (fp, jpg) {
            (Some(fp), Some(jpg)) => {
                let file = format!("thumb-{i}.jpg");
                archive.set(&format!("{PREFIX}{file}"), jpg.clone(), now)?;
                m.shots.push(Some(Slot { fp: fp.clone(), file }));
            }
            _ => m.shots.push(None),
        }
    }
    if m.shots.iter().any(Option::is_some) {
        archive.set(MANIFEST, serde_json::to_vec(&m).map_err(|e| crate::EngineError::Internal("thumbnails".into(), e.to_string()))?, now)?;
    }
    Ok(())
}
