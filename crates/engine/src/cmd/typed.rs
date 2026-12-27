use super::{block, export::Export, nav, scene};
use crate::{EditContext, Result, Session, ShotIndex, Target, save::SaveRequest};
use serde::Serialize;
use serde_json::{Value, json};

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
struct Select {
    targets: Vec<Target>,
}
#[derive(Serialize)]
struct InspectShot {
    #[serde(skip_serializing_if = "Option::is_none")]
    shot: Option<ShotIndex>,
}

impl Command {
    pub fn id(&self) -> &'static str {
        match self {
            Self::Action(action) => action.id(),
            Self::GoTo(_) => "nav.goto",
            Self::SetTime(_) => "time.set",
            Self::Select(_) => "select.set",
            Self::InspectShot(_) => "inspect.shot",
            Self::SetBlockText(_) => "block.text",
            Self::SetBlockHtml(_) => "block.html",
            Self::ChangeBlock(edit) => edit.id(),
            Self::Format(edit) => edit.id(),
            Self::CameraEdit(_) => "camera.edit",
            Self::Save(request) => request.id(),
            Self::Equation(op) => op.id(),
            Self::Archive(op) => op.id(),
            Self::Export(op) => op.id(),
        }
    }
}

impl Session {
    pub fn execute_typed(&mut self, context: EditContext, command: Command) -> Result<Value> {
        self.require_context(context)?;
        match command {
            Command::Action(action) => self.execute(action.id(), &json!({})),
            Command::GoTo(op) => self.dispatch("nav.goto", op, |s, _, op| nav::go_to(s, &op)),
            Command::SetTime(time) => self.dispatch("time.set", time, |s, _, time| nav::set_time(s, time)),
            Command::Select(targets) => self.dispatch("select.set", Select { targets }, |s, _, op| nav::select(s, op.targets)),
            Command::InspectShot(shot) => self.dispatch("inspect.shot", InspectShot { shot }, |s, _, op| nav::inspect(s, op.shot)),
            Command::SetBlockText(edit) => self.dispatch("block.text", edit, |s, _, e| block::apply_text(s, &e.target, &e.html)),
            Command::SetBlockHtml(edit) => self.dispatch("block.html", edit, |s, _, e| block::apply_html(s, &e.target, &e.html)),
            Command::ChangeBlock(edit) => self.dispatch(edit.id(), edit, |s, _, e| e.apply(s)),
            Command::Format(edit) => self.dispatch(edit.id(), edit, |s, _, e| e.apply(s)),
            Command::CameraEdit(edit) => self.dispatch("camera.edit", edit, |s, _, e| e.apply(s)),
            Command::Save(request) => self.dispatch(request.id(), request, |s, _, request| s.save_now(&request)),
            Command::Equation(op) => self.dispatch(op.id(), op, |s, _, op| op.run(s)),
            Command::Archive(op) => self.dispatch(op.id(), op, |s, _, op| op.run(s)),
            Command::Export(op) => self.dispatch(op.id(), op, |s, _, op| op.write(s)),
        }
    }
}
