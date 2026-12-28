use egui::{Key, KeyboardShortcut, Modifiers};
use serde_json::json;

use crate::app::LythosApp;
use crate::backstage::Page;
use crate::state::{Strip, ViewMode};

/// The command registry supplies labels and accelerators. Items override the
/// label for the desktop menu or name an action local to the editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Entry {
    Command(&'static str),
    Item(&'static str, &'static str),
    Menu(&'static str, &'static [Entry]),
    Line,
    Recent,
}

use Entry::{Command, Item, Line, Menu, Recent};

pub fn shortcut(id: &str) -> Option<&'static str> {
    Some(match id {
        "page.settings" => "Cmd+,",
        "quit" => "Cmd+Q",
        "page.export" => "Cmd+Shift+E",
        "command.search" => "Cmd+/",
        "list.bullets" => "Cmd+Shift+8",
        "list.numbers" => "Cmd+Shift+7",
        "align.left" => "Cmd+Shift+L",
        "align.center" => "Cmd+Shift+C",
        "align.right" => "Cmd+Shift+R",
        "view.normal" => "Cmd+1",
        "view.sorter" => "Cmd+2",
        "show.chat" => "Cmd+Shift+A",
        "zoom.in" => "Cmd+=",
        "zoom.out" => "Cmd+-",
        "zoom.fit" => "Cmd+0",
        "present.first" => "F5",
        "present.here" => "Shift+F5",
        _ => return lythos_engine::find_command(id)?.shortcut,
    })
}

// Match Save As before egui can consume it as Save.
pub(crate) const FILE_SHORTCUTS: [&str; 5] = ["file.save_as", "file.save", "file.close", "file.new", "file.open"];

pub(crate) fn binding(id: &str) -> Option<KeyboardShortcut> {
    let text = shortcut(id)?;
    let (mods, key) = match text.rsplit_once('+') {
        Some(("Cmd+Shift", key)) => (Modifiers::COMMAND | Modifiers::SHIFT, key),
        Some(("Cmd", key)) => (Modifiers::COMMAND, key),
        Some(("Shift", key)) => (Modifiers::SHIFT, key),
        None => (Modifiers::NONE, text),
        _ => return None,
    };
    Some(KeyboardShortcut::new(mods, Key::from_name(key)?))
}

/// macOS intercepts accelerators before egui. Replay editing keys so the
/// focused field, slide list or stage gets the same event as a physical key.
pub fn replay_key(id: &str) -> Option<KeyboardShortcut> {
    match id {
        "edit.delete" => Some(KeyboardShortcut::new(Modifiers::NONE, Key::Backspace)),
        "command.search" | "format.maths" | "edit.duplicate" | "edit.select_all" | "edit.undo" | "edit.redo" => {
            binding(id)
        }
        _ if FILE_SHORTCUTS.contains(&id) => binding(id),
        _ => None,
    }
}

const FILE: &[Entry] = &[
    Command("file.new"),
    Item("file.open", "Open…"),
    Command("file.close"),
    Recent,
    Line,
    Command("file.save"),
    Item("file.save_as", "Save As…"),
    Line,
    Item("import", "Import…"),
    Item("page.export", "Export…"),
    Item("export.folder", "Export Folder…"),
    Item("font.add", "Add Font File…"),
    Line,
    Item("page.info", "Deck Info"),
];

const EDIT: &[Entry] = &[
    Command("edit.undo"),
    Command("edit.redo"),
    Line,
    Command("edit.cut"),
    Command("edit.copy"),
    Command("edit.paste"),
    Command("edit.duplicate"),
    Item("edit.delete", "Delete"),
    Command("edit.select_all"),
    Line,
    Item("command.search", "Find a Command…"),
];

const LAYOUT: &[Entry] = &[
    Item("layout.title", "Title Slide"),
    Item("layout.content", "Title and Text"),
    Item("layout.columns", "Two Columns"),
    Item("layout.section", "Section Header"),
    Item("layout.centred", "Centred Text"),
    Item("layout.title-only", "Title Only"),
    Item("layout.blank", "Blank"),
];

const INSERT: &[Entry] = &[
    Item("shot.new", "New Slide"),
    Menu("New Slide with Layout", LAYOUT),
    Item("shot.continue", "Continue This Card"),
    Item("shot.duplicate", "Duplicate Slide"),
    Item("section", "Section Name…"),
    Line,
    Item("insert.text", "Text Box"),
    Command("insert.equation"),
    Item("insert.picture", "Picture…"),
    Item("insert.box", "Box from This Deck…"),
    Item("insert.label", "3D Label"),
    Item("insert.link", "Link…"),
];

const STYLE: &[Entry] = &[Item("kind.tag", "Tag"), Item("kind.title", "Title"), Item("kind.text", "Paragraph")];

const FORMAT: &[Entry] = &[
    Command("format.bold"),
    Command("format.italic"),
    Command("format.underline"),
    Command("format.strike"),
    Command("format.sup"),
    Command("format.sub"),
    Command("format.maths"),
    Line,
    Item("format.grow", "Bigger"),
    Item("format.shrink", "Smaller"),
    Command("format.clear"),
    Line,
    Item("list.bullets", "Bullets"),
    Item("list.numbers", "Numbering"),
    Line,
    Item("align.left", "Align Left"),
    Item("align.center", "Centre"),
    Item("align.right", "Align Right"),
    Command("format.balance"),
    Line,
    Menu("Block Style", STYLE),
];

const SLIDE: &[Entry] = &[
    Item("slide.previous", "Previous Slide"),
    Item("slide.next", "Next Slide"),
    Line,
    Item("start.key", "Start On Key"),
    Item("start.once", "Start At Once"),
    Line,
    Item("shot.hide", "Hide or Show Slide"),
    Command("shot.join"),
    Item("shot.delete", "Delete Slide"),
    Line,
    Item("camera", "Move Camera"),
];

const APPEARANCE: &[Entry] =
    &[Item("theme.light", "Light"), Item("theme.dark", "Dark"), Item("theme.system", "Match System")];

const VIEW: &[Entry] = &[
    Item("view.normal", "Normal"),
    Item("view.sorter", "Slide Sorter"),
    Line,
    Item("show.thumbs", "Thumbnails"),
    Item("show.timeline", "Timeline"),
    Item("show.notes", "Speaker Notes"),
    Line,
    Item("show.format", "Format Pane"),
    Item("show.elements", "3D Elements"),
    Item("show.code", "Code"),
    Item("show.chat", "Chat"),
    Line,
    Item("zoom.in", "Zoom In"),
    Item("zoom.out", "Zoom Out"),
    Item("zoom.fit", "Fit to Window"),
    Line,
    Menu("Appearance", APPEARANCE),
];

const SHOW: &[Entry] = &[
    Item("present.first", "Present from Beginning"),
    Item("present.here", "Present from This Slide"),
    Line,
    Item("presenter", "Presenter View"),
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
    fn native_editing_keys_follow_the_command_shortcuts() {
        assert_eq!(replay_key("command.search"), Some(KeyboardShortcut::new(Modifiers::COMMAND, Key::Slash)));
        assert_eq!(replay_key("file.save"), Some(KeyboardShortcut::new(Modifiers::COMMAND, Key::S)));
        assert_eq!(
            replay_key("file.save_as"),
            Some(KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::S))
        );
        assert_eq!(replay_key("edit.delete"), Some(KeyboardShortcut::new(Modifiers::NONE, Key::Backspace)));
        assert_eq!(replay_key("format.bold"), None);
    }

    #[test]
    fn no_two_entries_share_a_shortcut_or_a_place() {
        fn walk(entries: &[Entry], keys: &mut HashSet<&str>, ids: &mut HashSet<&str>) {
            let mut labels = HashSet::new();
            for entry in entries {
                let (id, label) = match *entry {
                    Command(id) => (id, lythos_engine::find_command(id).unwrap().label),
                    Item(id, label) => (id, label),
                    Menu(label, children) => {
                        assert!(labels.insert(label));
                        walk(children, keys, ids);
                        continue;
                    }
                    Line | Recent => continue,
                };
                assert!(ids.insert(id), "{id} twice");
                assert!(labels.insert(label), "{label} twice");
                if let Some(key) = shortcut(id) {
                    assert!(binding(id).is_some(), "cannot parse {key} for {id}");
                    assert!(keys.insert(key), "{key} twice");
                }
            }
        }
        let (mut keys, mut ids) = (HashSet::new(), HashSet::new());
        for (_, entries) in MENUS {
            walk(entries, &mut keys, &mut ids);
        }
    }
}
