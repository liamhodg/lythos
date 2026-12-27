//! Typed Rust entry points. Legacy decoders call the same implementations.
//! Encoding for diagnostics or replay never supplies inputs to an edit.
use super::{block, export::Export, nav, scene};
use crate::{EditContext, Result, Session, ShotIndex, Target, save::SaveRequest};
use serde::Serialize;
use serde_json::{Value, json};

// One mapping serves typed dispatch and registry schema generation. The
// parameterless handlers still use the registry for policy and behavior.
macro_rules! actions {
    ($($name:ident => $id:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Action { $($name),+ }

        impl Action {
            pub fn id(self) -> &'static str {
                match self { $(Self::$name => $id),+ }
            }

            pub fn from_id(id:&str) -> Option<Self> {
                match id { $($id => Some(Self::$name),)+ _ => None }
            }
        }
    }
}

actions! {
    Next => "nav.next", Previous => "nav.prev", First => "nav.first", Last => "nav.last",
    Deselect => "select.clear", SelectAll => "edit.select_all",
    Undo => "edit.undo", Redo => "edit.redo", History => "edit.history",
    Copy => "edit.copy", Cut => "edit.cut", Delete => "edit.delete", Duplicate => "edit.duplicate",
    Close => "file.close", InspectDeck => "inspect.deck", ListMembers => "archive.list",
    ListStyles => "design.styles", ListEquations => "inspect.equations",
    InstallRuntime => "deck.runtime", ContinueCard => "shot.continue",
}

/// A command for the active document at a specific revision.
pub enum Command {
    Action(Action),
    GoTo(nav::GoTo),
    SetTime(nav::ShotTime),
    Select(Vec<Target>),
    InspectShot(Option<ShotIndex>),
    SetBlockText(block::SetBlockText),
    SetBlockHtml(block::SetBlockText),
    ChangeBlock(block::BlockChange),
    Format(block::Format),
    CameraEdit(scene::CameraEdit),
    Save(SaveRequest),
    Export(Export),
    Equation(super::equation::Equation),
    Archive(super::file::ArchiveOperation),
}

#[derive(Serialize)]
struct Selection<'a> {
    targets: &'a [Target],
}
#[derive(Serialize)]
struct InspectShot {
    #[serde(skip_serializing_if = "Option::is_none")]
    shot: Option<ShotIndex>,
}

impl Session {
    pub fn execute_typed(&mut self, context: EditContext, command: Command) -> Result<Value> {
        self.require_context(context)?;
        match command {
            Command::Action(action) => self.execute(action.id(), &json!({})),
            Command::GoTo(op) => self.dispatch("nav.goto", &op, |s, _| nav::go_to(s, &op)),
            Command::SetTime(time) => self.dispatch("time.set", &time, |s, _| nav::set_time(s, time)),
            Command::Select(targets) => self.dispatch("select.set", &Selection { targets: &targets }, |s, _| nav::select(s, &targets)),
            Command::InspectShot(shot) => self.dispatch("inspect.shot", &InspectShot { shot }, |s, _| nav::inspect(s, shot)),
            Command::SetBlockText(edit) => edit.execute(self, context),
            Command::SetBlockHtml(edit) => self.dispatch("block.html", &edit, |s, _| block::apply_html(s, &edit.target, &edit.html)),
            Command::ChangeBlock(edit) => self.dispatch(edit.id(), &edit, |s, _| edit.apply(s)),
            Command::Format(edit) => self.dispatch(edit.id(), &edit, |s, _| edit.apply(s)),
            Command::CameraEdit(edit) => edit.execute(self, context),
            Command::Save(request) => self.dispatch(request.id(), &request, |s, _| s.save_now(&request)),
            Command::Equation(op) => self.dispatch_owned(op.id(), op, |s, _, op| op.run(s)),
            Command::Archive(op) => self.dispatch_owned(op.id(), op, |s, _, op| op.run(s)),
            Command::Export(op) => self.dispatch(op.id(), &op, |s, _| op.write(s)),
        }
    }
}
