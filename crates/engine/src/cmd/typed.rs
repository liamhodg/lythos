use super::file::ArchiveOperation;
use crate::{EditContext, Result, Session};
use serde_json::Value;

/// The JSON adapter and checked Rust dispatcher share this internal handler.
pub(super) trait TypedCommand: Sized {
    const ID: &'static str;
    fn decode(params: &Value) -> Result<Self>;
    fn schema() -> Value;
    fn run(self, session: &mut Session) -> Result<Value>;
}

/// A registered input for [`Session::execute_typed`]. Callers cannot invoke
/// the underlying handler without a revision check and dispatch.
///
/// ```compile_fail,E0599
/// fn bypass<T: lythos_engine::Command>(op: T, s: &mut lythos_engine::Session) {
///     let _ = op.run(s);
/// }
/// ```
pub trait Command: Checked {
    const ID: &'static str;
}

impl<T: TypedCommand> Command for T {
    const ID: &'static str = T::ID;
}

// This module is private. Only engine types can implement the checked entry point.
pub trait Checked {
    fn dispatch(self, session: &mut Session, context: EditContext) -> Result<Value>;
}

impl<T: TypedCommand> Checked for T {
    fn dispatch(self, session: &mut Session, context: EditContext) -> Result<Value> {
        session.require_context(context)?;
        session.enabled_command(T::ID)?;
        self.run(session)
    }
}

impl Session {
    pub fn execute_typed<T: Command>(&mut self, context: EditContext, op: T) -> Result<Value> {
        op.dispatch(self, context)
    }

    /// Archive operations have several IDs and carry unencoded member bytes.
    pub fn execute_archive(&mut self, context: EditContext, op: ArchiveOperation) -> Result<Value> {
        self.require_context(context)?;
        self.enabled_command(op.id())?;
        op.run(self)
    }
}
