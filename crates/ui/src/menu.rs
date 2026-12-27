use egui::{Key, Modifiers};
use serde_json::json;

use crate::app::LythosApp;
use crate::backstage::Page;
use crate::state::{Strip, ViewMode};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    Press(Modifiers, Key),
    Cut,
    Copy,
    Paste,
    Run(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Entry {
    /// Label, shortcut as the system writes it ("" for none), effect.
    Item(&'static str, &'static str, Does),
    Menu(&'static str, &'static [Entry]),
    Line,
    /// The decks opened lately; the host fills it.
    Recent,
}

use Does::{Press, Run};
use Entry::{Item, Line, Menu, Recent};

const CMD: Modifiers = Modifiers::COMMAND;
const CMD_SHIFT: Modifiers = Modifiers { alt: false, ctrl: false, shift: true, mac_cmd: false, command: true };

const FILE: &[Entry] = &[
    Item("New", "Cmd+N", Press(CMD, Key::N)),
    Item("Open…", "Cmd+O", Press(CMD, Key::O)),
    Recent,
    Line,
    Item("Save", "Cmd+S", Press(CMD, Key::S)),
    Item("Save As…", "Cmd+Shift+S", Press(CMD_SHIFT, Key::S)),
    Line,
    Item("Import…", "", Run("import")),
    Item("Export…", "Cmd+Shift+E", Run("page.export")),
    Item("Export Folder…", "", Run("export.folder")),
    Item("Add Font File…", "", Run("font.add")),
    Line,
    Item("Deck Info", "", Run("page.info")),
];

const EDIT: &[Entry] = &[
    Item("Undo", "Cmd+Z", Press(CMD, Key::Z)),
    Item("Redo", "Cmd+Shift+Z", Press(CMD_SHIFT, Key::Z)),
    Line,
    Item("Cut", "Cmd+X", Does::Cut),
    Item("Copy", "Cmd+C", Does::Copy),
    Item("Paste", "Cmd+V", Does::Paste),
    Item("Duplicate", "Cmd+D", Press(CMD, Key::D)),
    Item("Delete", "", Press(Modifiers::NONE, Key::Backspace)),
    Item("Select All", "Cmd+A", Press(CMD, Key::A)),
    Line,
    Item("Find a Command…", "Cmd+/", Press(CMD, Key::Slash)),
];

const LAYOUT: &[Entry] = &[
    Item("Title Slide", "", Run("layout.title")),
    Item("Title and Text", "", Run("layout.content")),
    Item("Two Columns", "", Run("layout.columns")),
    Item("Section Header", "", Run("layout.section")),
    Item("Centred Text", "", Run("layout.centred")),
    Item("Title Only", "", Run("layout.title-only")),
    Item("Blank", "", Run("layout.blank")),
];

const INSERT: &[Entry] = &[
    Item("New Slide", "Cmd+Shift+N", Run("shot.new")),
    Menu("New Slide with Layout", LAYOUT),
    Item("Continue This Card", "", Run("shot.continue")),
    Item("Duplicate Slide", "", Run("shot.duplicate")),
    Item("Section Name…", "", Run("section")),
    Line,
    Item("Text Box", "", Run("insert.text")),
    Item("Equation", "Cmd+Shift+M", Run("insert.equation")),
    Item("Picture…", "", Run("insert.picture")),
    Item("Box from This Deck…", "", Run("insert.box")),
    Item("3D Label", "", Run("insert.label")),
    Item("Link…", "Cmd+K", Run("insert.link")),
];

const STYLE: &[Entry] = &[Item("Tag", "", Run("kind.tag")), Item("Title", "", Run("kind.title")), Item("Paragraph", "", Run("kind.text"))];

const FORMAT: &[Entry] = &[
    Item("Bold", "Cmd+B", Run("mark.bold")),
    Item("Italic", "Cmd+I", Run("mark.italic")),
    Item("Underline", "Cmd+U", Run("mark.underline")),
    Item("Strikethrough", "Cmd+Shift+X", Run("mark.strike")),
    Item("Superscript", "", Run("mark.sup")),
    Item("Subscript", "", Run("mark.sub")),
    Item("Inline Maths", "Cmd+M", Press(CMD, Key::M)),
    Line,
    Item("Bigger", "Cmd+Shift+.", Run("format.grow")),
    Item("Smaller", "Cmd+Shift+,", Run("format.shrink")),
    Item("Clear Formatting", "", Run("format.clear")),
    Line,
    Item("Bullets", "Cmd+Shift+8", Run("list.bullets")),
    Item("Numbering", "Cmd+Shift+7", Run("list.numbers")),
    Line,
    Item("Align Left", "Cmd+Shift+L", Run("align.left")),
    Item("Centre", "Cmd+Shift+C", Run("align.center")),
    Item("Align Right", "Cmd+Shift+R", Run("align.right")),
    Item("Balance Lines", "", Run("format.balance")),
    Line,
    Menu("Block Style", STYLE),
];

const SLIDE: &[Entry] = &[
    Item("Previous Slide", "", Run("slide.previous")),
    Item("Next Slide", "", Run("slide.next")),
    Line,
    Item("Start On Key", "", Run("start.key")),
    Item("Start At Once", "", Run("start.once")),
    Line,
    Item("Hide or Show Slide", "Cmd+Shift+H", Run("shot.hide")),
    Item("Join Previous Slide", "", Run("shot.join")),
    Item("Delete Slide", "", Run("shot.delete")),
    Line,
    Item("Move Camera", "", Run("camera")),
];

const APPEARANCE: &[Entry] =
    &[Item("Light", "", Run("theme.light")), Item("Dark", "", Run("theme.dark")), Item("Match System", "", Run("theme.system"))];

const VIEW: &[Entry] = &[
    Item("Normal", "Cmd+1", Run("view.normal")),
    Item("Slide Sorter", "Cmd+2", Run("view.sorter")),
    Line,
    Item("Thumbnails", "", Run("show.thumbs")),
    Item("Timeline", "", Run("show.timeline")),
    Item("Speaker Notes", "", Run("show.notes")),
    Line,
    Item("Format Pane", "", Run("show.format")),
    Item("3D Elements", "", Run("show.elements")),
    Item("Code", "", Run("show.code")),
    Item("Chat", "Cmd+Shift+A", Run("show.chat")),
    Line,
    Item("Zoom In", "Cmd+=", Run("zoom.in")),
    Item("Zoom Out", "Cmd+-", Run("zoom.out")),
    Item("Fit to Window", "Cmd+0", Run("zoom.fit")),
    Line,
    Menu("Appearance", APPEARANCE),
];

const SHOW: &[Entry] = &[
    Item("Present from Beginning", "F5", Run("present.first")),
    Item("Present from This Slide", "Shift+F5", Run("present.here")),
    Line,
    Item("Presenter View", "", Run("presenter")),
];

pub const MENUS: &[(&str, &[Entry])] =
    &[("File", FILE), ("Edit", EDIT), ("Insert", INSERT), ("Format", FORMAT), ("Slide", SLIDE), ("View", VIEW), ("Slide Show", SHOW)];

pub const ABOUT: &str = "page.about";
pub const SETTINGS: &str = "page.settings";
pub const QUIT: &str = "quit";

impl LythosApp {
    /// The deck opened lately, newest first: `(title, path)`.
    pub fn recent_decks(&self) -> Vec<(String, String)> {
        self.session.recent.items.iter().take(10).map(|i| (i.title.clone(), i.path.clone())).collect()
    }

    fn open_page(&mut self, page: Page) {
        self.ui.backstage = true;
        self.ui.backstage_page = page;
    }

    pub fn menu_opened(&mut self) {
        self.palette = None;
    }

    pub fn menu_action(&mut self, ctx: &egui::Context, id: &str) {
        match id {
            "quit" => return ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            "page.about" => return self.open_page(Page::About),
            "page.settings" => return self.open_page(Page::Settings),
            "theme.light" => return self.set_theme(0),
            "theme.dark" => return self.set_theme(1),
            "theme.system" => return self.set_theme(2),
            "import" => return self.open_page(Page::Import),
            _ => {}
        }
        if let Some(path) = id.strip_prefix("recent:") {
            if self.open_recent(path) {
                self.ui.backstage = false;
            }
            return;
        }
        if self.session.active().is_none() {
            return;
        }
        if !matches!(id, "page.export" | "page.info") {
            self.ui.backstage = false;
        }
        match id {
            "page.export" => self.open_page(Page::Export),
            "page.info" => self.open_page(Page::Info),
            "export.folder" => self.export_folder(),
            "font.add" => self.add_font_file(),
            "shot.new" => self.new_slide("content"),
            _ if id.starts_with("layout.") => self.new_slide(&id["layout.".len()..]),
            "shot.continue" => {
                self.run_typed(lythos_engine::Command::Action(lythos_engine::Action::ContinueCard));
            }
            "shot.duplicate" | "shot.hide" | "shot.join" | "shot.delete" => self.slide_command(id),
            "section" => self.edit_card_tag(),
            "insert.text" => {
                self.run("insert.text", json!({ "kind": "text", "free": true }));
            }
            "insert.equation" => self.insert_equation(),
            "insert.picture" => self.insert_picture_file(),
            "insert.box" => self.ui.gallery_open = true,
            "insert.link" => self.ui.link = Some(String::new()),
            "insert.label" => {
                let group = self
                    .session
                    .active()
                    .and_then(|d| d.live.shots.get(d.live.cur).and_then(|s| s.show.first().cloned()).or_else(|| d.live.groups.first().cloned()));
                match group {
                    Some(g) => {
                        self.set_camera_mode(false);
                        self.scene.new_label = Some(g);
                    }
                    None => self.toast = Some(crate::toast::Toast::info("This deck lists no scene groups to place a label in.")),
                }
            }
            "kind.tag" | "kind.title" | "kind.text" => {
                if let Some(t) = self.selected_block().filter(|_| self.editing.is_none()) {
                    use lythos_engine::cmd::block::{BlockChange, BlockTarget, Change, TextKind};
                    let kind = match id {
                        "kind.tag" => TextKind::Tag,
                        "kind.title" => TextKind::Title,
                        _ => TextKind::Text,
                    };
                    let change = BlockChange { target: BlockTarget::at(t.slide, t.block), change: Change::Kind { kind } };
                    self.run_typed(lythos_engine::Command::ChangeBlock(change));
                }
            }
            "mark.bold" | "mark.italic" | "mark.underline" | "mark.strike" | "mark.sup" | "mark.sub" => {
                let mark = &id[5..];
                if self.editing.is_none() && ctx.egui_wants_keyboard_input() {
                    return;
                }
                if self.editing.is_some() {
                    self.edit_exec(mark);
                } else if self.selected_block().is_some() {
                    use lythos_engine::cmd::block::{Format, Formatting};
                    let style = match mark {
                        "bold" => Formatting::Bold {},
                        "italic" => Formatting::Italic {},
                        "underline" => Formatting::Underline {},
                        "strike" => Formatting::Strike {},
                        "sup" => Formatting::Superscript {},
                        _ => Formatting::Subscript {},
                    };
                    self.run_typed(lythos_engine::Command::Format(Format { target: None, style }));
                }
            }
            "list.bullets" => self.toggle_list(false),
            "list.numbers" => self.toggle_list(true),
            "format.grow" | "format.shrink" | "format.clear" | "format.balance" | "align.left" | "align.center" | "align.right" => {
                if self.editing.is_some() {
                    // These change the whole block: hand over what was typed first.
                    if !self.commit_burst() {
                        return;
                    }
                    self.end_edit();
                }
                if self.session.active().is_some_and(|d| d.selection.targets.is_empty()) {
                    return;
                }
                use lythos_engine::cmd::block::{Alignment, Format, Formatting};
                let style = match id {
                    "align.left" => Formatting::Align { value: Alignment::Left },
                    "align.center" => Formatting::Align { value: Alignment::Center },
                    "align.right" => Formatting::Align { value: Alignment::Right },
                    "format.grow" => Formatting::Grow { from: None },
                    "format.shrink" => Formatting::Shrink { from: None },
                    "format.clear" => Formatting::Clear {},
                    _ => Formatting::Balance { value: None },
                };
                self.run_typed(lythos_engine::Command::Format(Format { target: None, style }));
            }
            "slide.previous" => self.step_slide(-1),
            "slide.next" => self.step_slide(1),
            "start.key" | "start.once" => {
                self.run("shot.set", json!({ "set": { "still": id == "start.once" } }));
            }
            "camera" => {
                let on = !self.scene.camera;
                self.set_camera_mode(on);
            }
            "view.normal" => self.ui.view = ViewMode::Normal,
            "view.sorter" => self.ui.view = ViewMode::Sorter,
            "show.thumbs" => self.ui.show_thumbs = !self.ui.show_thumbs,
            "show.timeline" | "show.notes" => {
                let strip = if id == "show.notes" { Strip::Notes } else { Strip::Timeline };
                self.ui.show_strip = !(self.ui.show_strip && self.ui.strip == strip);
                self.ui.strip = strip;
            }
            "show.format" => self.ui.pane_hidden = !self.ui.pane_hidden,
            "show.elements" => self.ui.elements_open = !self.ui.elements_open,
            "show.code" => self.ui.code_open = !self.ui.code_open,
            "show.chat" => self.ui.chat_open = !self.ui.chat_open,
            "zoom.in" => self.ui.zoom = Some((self.ui.zoom.unwrap_or(self.ui.fit_scale) * 1.25).min(4.0)),
            "zoom.out" => self.ui.zoom = Some((self.ui.zoom.unwrap_or(self.ui.fit_scale) / 1.25).max(0.1)),
            "zoom.fit" => self.ui.zoom = None,
            "present.first" => self.start_show(crate::present::From::Beginning),
            "present.here" => self.start_show(crate::present::From::CurrentShot),
            "presenter" => self.present.opts.presenter_view = !self.present.opts.presenter_view,
            _ => {}
        }
    }

    fn set_theme(&mut self, mode: usize) {
        self.ui.theme_mode = mode;
        if mode < 2 {
            self.ui.brightness = if mode == 1 { crate::theme::Brightness::Dark } else { crate::theme::Brightness::Light };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn no_two_entries_share_a_shortcut_or_a_place() {
        fn walk(entries: &'static [Entry], path: &str, keys: &mut HashSet<&'static str>, ids: &mut HashSet<String>) {
            for e in entries {
                match e {
                    Item(label, key, _) => {
                        assert!(ids.insert(format!("{path}/{label}")), "{path}/{label} twice");
                        assert!(key.is_empty() || keys.insert(key), "{key} twice");
                    }
                    Menu(label, children) => walk(children, &format!("{path}/{label}"), keys, ids),
                    Line | Recent => {}
                }
            }
        }
        let (mut keys, mut ids) = (HashSet::new(), HashSet::new());
        for (label, entries) in MENUS {
            walk(entries, label, &mut keys, &mut ids);
        }
    }
}
