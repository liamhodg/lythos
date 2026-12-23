//! The decks opened or saved lately, kept across launches for File > Recent.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// How many decks the list holds.
const KEEP: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    pub title: String,
    /// When it was last opened or saved, in seconds since 1970.
    pub at: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Recent {
    /// Where the list is kept; `None` keeps it in memory only.
    file: Option<PathBuf>,
    pub items: Vec<Item>,
}

/// `<app data>/Lythos/recent.json` for this platform (`LYTHOS_RECENT_FILE` overrides it).
pub fn default_file() -> Option<PathBuf> {
    if let Some(f) = std::env::var_os("LYTHOS_RECENT_FILE") {
        return Some(PathBuf::from(f));
    }
    crate::recovery::default_dir().and_then(|d| d.parent().map(|p| p.join("recent.json")))
}

impl Recent {
    /// The list kept in `file`, read now.
    pub fn at(file: Option<PathBuf>) -> Self {
        let items = file
            .as_ref()
            .and_then(|f| crate::io::read_file(&f.to_string_lossy()).ok())
            .and_then(|b| serde_json::from_slice::<Vec<Item>>(&b).ok())
            .unwrap_or_default();
        Recent { file, items }
    }

    pub fn with_default_file() -> Self {
        Self::at(default_file())
    }

    /// `path` was opened or saved: it goes to the top.
    pub fn touch(&mut self, path: &str, title: &str, now: u64) {
        self.items.retain(|i| i.path != path);
        self.items.insert(0, Item { path: path.to_owned(), title: title.to_owned(), at: now });
        self.items.truncate(KEEP);
        self.store();
    }

    pub fn remove(&mut self, path: &str) {
        self.items.retain(|i| i.path != path);
        self.store();
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.store();
    }

    /// Best effort: a list that cannot be written is simply not remembered.
    fn store(&self) {
        let Some(f) = &self.file else { return };
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.items) {
            if let Some(dir) = f.parent() {
                let _ = crate::io::create_dir_all(&dir.to_string_lossy());
            }
            let _ = crate::io::write_file(&f.to_string_lossy(), &bytes);
        }
    }
}
