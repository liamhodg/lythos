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
    Item("Close", "Cmd+W", Press(CMD, Key::W)),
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

const STYLE: &[Entry] = &[
    Item("Tag", "", Run("kind.tag")),
    Item("Title", "", Run("kind.title")),
    Item("Paragraph", "", Run("kind.text")),
];

const FORMAT: &[Entry] = &[
    Item("Bold", "Cmd+B", Run("format.bold")),
    Item("Italic", "Cmd+I", Run("format.italic")),
    Item("Underline", "Cmd+U", Run("format.underline")),
    Item("Strikethrough", "Cmd+Shift+X", Run("format.strike")),
    Item("Superscript", "", Run("format.sup")),
    Item("Subscript", "", Run("format.sub")),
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

const APPEARANCE: &[Entry] = &[
    Item("Light", "", Run("theme.light")),
    Item("Dark", "", Run("theme.dark")),
    Item("Match System", "", Run("theme.system")),
];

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

pub const MENUS: &[(&str, &[Entry])] = &[
    ("File", FILE),
    ("Edit", EDIT),
    ("Insert", INSERT),
    ("Format", FORMAT),
    ("Slide", SLIDE),
    ("View", VIEW),
    ("Slide Show", SHOW),
];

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
            "theme.light" => return self.ui.set_theme(0),
            "theme.dark" => return self.ui.set_theme(1),
            "theme.system" => return self.ui.set_theme(2),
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
            _ if id.starts_with("layout.") => self.new_slide(&id["layout.".len()..]),
            "section" => self.edit_card_tag(),
            "insert.label" => self.begin_label(),
            "kind.tag" | "kind.title" | "kind.text" => {
                self.run_on_block("block.kind", json!({ "kind": &id["kind.".len()..] }))
            }
            // A native shortcut in a text field must not format a block on the stage.
            _ if !self.edit.is_active()
                && ctx.egui_wants_keyboard_input()
                && lythos_engine::cmd::block::inline_tag(id).is_some() => {}
            "list.bullets" => self.toggle_list(false),
            "list.numbers" => self.toggle_list(true),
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
            "show.timeline" => self.ui.toggle_strip(Strip::Timeline),
            "show.notes" => self.ui.toggle_strip(Strip::Notes),
            "show.format" => self.ui.pane_hidden = !self.ui.pane_hidden,
            "show.elements" => self.ui.elements_open = !self.ui.elements_open,
            "show.code" => self.ui.code_open = !self.ui.code_open,
            "show.chat" => self.ui.chat_open = !self.ui.chat_open,
            "zoom.in" => self.ui.zoom_by(1.25),
            "zoom.out" => self.ui.zoom_by(1.0 / 1.25),
            "zoom.fit" => self.ui.zoom = None,
            "present.first" => self.start_show(crate::present::From::Beginning),
            "present.here" => self.start_show(crate::present::From::CurrentShot),
            "presenter" => self.present.opts.presenter_view = !self.present.opts.presenter_view,
            _ => self.run_command(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn no_two_entries_share_a_shortcut_or_a_place() {
        fn walk(
            entries: &'static [Entry],
            path: &str,
            keys: &mut HashSet<&'static str>,
            ids: &mut HashSet<String>,
        ) {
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
