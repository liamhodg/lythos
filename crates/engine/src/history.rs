//! Bounded undo/redo history with shared archive snapshot accounting.

use lythos_archive::Archive;

use crate::types::{EngineError, Live, Result, Selection, ShotInfo};

#[derive(Clone, Copy)]
pub(crate) enum EditKind {
    Ordinary,
    Structure,
    Archive,
    Equation { at: (usize, usize), merge: bool },
}

/// Authored shots come from the running page. The archive alone cannot recover
/// their original order or which of them shared a card before the first edit.
#[derive(Clone, Debug)]
pub(crate) struct ShotState {
    shots: Vec<ShotInfo>,
    current: usize,
}

impl ShotState {
    pub(crate) fn capture(live: &Live) -> Self {
        Self { shots: live.shots.clone(), current: live.cur }
    }

    pub(crate) fn take(live: &mut Live) -> Self {
        Self { shots: std::mem::take(&mut live.shots), current: live.cur }
    }

    pub(crate) fn swap(&mut self, live: &mut Live) {
        std::mem::swap(&mut self.shots, &mut live.shots);
        std::mem::swap(&mut self.current, &mut live.cur);
    }

    fn bytes(&self) -> u64 {
        let mut bytes = self.shots.capacity() * size_of::<ShotInfo>();
        for shot in &self.shots {
            bytes += shot.key.capacity() + shot.show.capacity() * size_of::<String>();
            bytes += shot.show.iter().map(String::capacity).sum::<usize>();
        }
        bytes as u64
    }
}

/// Snapshots share member bytes. Restore reparses the models from the archive.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub archive: Archive,
}

/// Bytes of `a` that `b` does not share: members that are absent from `b` or whose buffer is not
/// the same allocation. This is what keeping `a` alongside `b` actually costs.
pub fn unshared_bytes(a: &Archive, b: &Archive) -> u64 {
    a.iter()
        .filter(|(path, entry)| {
            b.get(path).is_none_or(|other| !std::ptr::eq(entry.bytes.as_ref(), other.bytes.as_ref()))
        })
        .map(|(_, entry)| entry.bytes.len() as u64)
        .sum()
}

#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub label: String,
    pub snapshot: Snapshot,
    pub selection: Selection,
    pub(crate) shots: Option<ShotState>,
    /// Bytes this step holds that its neighbouring state does not.
    pub cost: u64,
}

impl HistoryEntry {
    pub(crate) fn update_cost(&mut self, current: &Archive) {
        self.cost =
            unshared_bytes(&self.snapshot.archive, current) + self.shots.as_ref().map_or(0, ShotState::bytes);
    }
}

pub const UNDO_LIMIT: usize = 200;
pub const UNDO_BYTE_BUDGET: u64 = 256 << 20;

#[derive(Clone, Debug)]
pub struct History {
    pub undo: Vec<HistoryEntry>,
    pub redo: Vec<HistoryEntry>,
    pub limit: usize,
    pub byte_limit: u64,
    pub(crate) equation: Option<(usize, usize)>,
}

impl Default for History {
    fn default() -> Self {
        History {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: UNDO_LIMIT,
            byte_limit: UNDO_BYTE_BUDGET,
            equation: None,
        }
    }
}

impl History {
    // Keep the first before-image of a typing burst. Merging after trim can lose
    // unrelated entries and charge the last keystroke instead of the whole burst.
    pub(crate) fn commit(&mut self, mut step: HistoryEntry, current: &Archive, kind: EditKind) {
        let (equation, merge) = match kind {
            EditKind::Equation { at, merge } => (Some(at), merge),
            _ => (None, false),
        };
        if merge
            && equation.is_some()
            && self.equation == equation
            && let Some(first) = self.undo.last_mut().filter(|first| first.label == step.label)
        {
            first.update_cost(current);
        } else {
            step.update_cost(current);
            self.undo.push(step);
        }
        self.equation = equation;
        self.redo.clear();
        self.trim(false);
    }

    pub(crate) fn take(&mut self, redo: bool) -> Result<HistoryEntry> {
        let (stack, action) = if redo { (&mut self.redo, "redo") } else { (&mut self.undo, "undo") };
        let step = stack.pop().ok_or_else(|| EngineError::Other(format!("nothing to {action}")))?;
        self.equation = None;
        Ok(step)
    }

    pub(crate) fn moved(&mut self, step: HistoryEntry, redo: bool) {
        if redo {
            self.undo.push(step);
        } else {
            self.redo.push(step);
        }
        // The inverse step can be much larger than the original (e.g. adding a file).
        self.trim(!redo);
    }

    /// Both stacks share one budget. Evict the most distant states first,
    /// breaking ties in favour of the operation that reverses the last action.
    /// A single step can exceed the byte budget so that action stays reversible.
    pub(crate) fn trim(&mut self, prefer_redo: bool) {
        let (first, second) =
            if prefer_redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let mut bytes = 0;
        let mut kept = 0;
        let mut keep = [0, 0];
        // Each retained stack has to be contiguous from the current state.
        for depth in 0..first.len().max(second.len()) {
            for (side, stack) in [first.as_slice(), second.as_slice()].into_iter().enumerate() {
                if kept == self.limit || keep[side] != depth || depth >= stack.len() {
                    continue;
                }
                let cost = stack[stack.len() - depth - 1].cost;
                if kept == 0 || bytes + cost <= self.byte_limit {
                    keep[side] += 1;
                    bytes += cost;
                    kept += 1;
                }
            }
        }
        first.drain(..first.len() - keep[0]);
        second.drain(..second.len() - keep[1]);
    }
}
