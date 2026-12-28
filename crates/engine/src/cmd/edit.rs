use serde_json::{Value, json};

use super::{CommandSpec, Requires, cmd, schema};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd("edit.undo", "Undo", &["Quick Access"], schema::empty, undo)
            .shortcut("Cmd+Z")
            .noundo()
            .requires(Requires::Undo),
        cmd("edit.redo", "Redo", &["Quick Access"], schema::empty, redo)
            .shortcut("Cmd+Shift+Z")
            .noundo()
            .requires(Requires::Redo),
        cmd("edit.history", "Undo history", &["Quick Access"], schema::empty, history)
            .noundo()
            .requires(Requires::Nothing),
    ]
}

fn undo(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({ "undone": s.undo()? }))
}

fn redo(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({ "redone": s.redo()? }))
}

fn history(s: &mut Session, _: &Value) -> Result<Value> {
    let Some(d) = s.active() else {
        return Ok(json!({ "undo": [], "redo": [] }));
    };
    Ok(json!({
        "undo": d.history.undo.iter().map(|e| e.label.clone()).collect::<Vec<_>>(),
        "redo": d.history.redo.iter().map(|e| e.label.clone()).collect::<Vec<_>>(),
    }))
}
