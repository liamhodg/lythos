//! Undo and redo.

use serde_json::{Value, json};

use super::{CommandSpec, always, can_redo, can_undo, cmd};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "edit.undo", "Undo", ["Quick Access"], Some("Cmd+Z"), "{} → {undone}", can_undo, undo),
        cmd!(noundo "edit.redo", "Redo", ["Quick Access"], Some("Cmd+Shift+Z"), "{} → {redone}", can_redo, redo),
        cmd!(query "edit.history", "Undo history", ["Quick Access"], None, "{} → {undo: [label], redo: [label]}", always, history),
    ]
}

fn undo(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({ "undone": s.undo()? }))
}

fn redo(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({ "redone": s.redo()? }))
}

fn history(s: &mut Session, _: &Value) -> Result<Value> {
    let Some(d) = s.active() else { return Ok(json!({ "undo": [], "redo": [] })) };
    Ok(json!({
        "undo": d.history.undo.iter().map(|e| e.label.clone()).collect::<Vec<_>>(),
        "redo": d.history.redo.iter().map(|e| e.label.clone()).collect::<Vec<_>>(),
    }))
}
