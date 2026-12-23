//! The Mac's menu bar, built from [`lythos_ui::menu`]. The system takes a menu shortcut before
//! the window sees it, so entries that stand for keys are put back as those keys.

use std::sync::mpsc::{Receiver, channel};

use egui::{Event, Key, Modifiers};
use lythos_ui::LythosApp;
use lythos_ui::menu::{ABOUT, Does, Entry, MENUS, QUIT, SETTINGS};
use muda::accelerator::Accelerator;
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

pub struct NativeMenu {
    chosen: Receiver<String>,
    /// The recent decks the bar was built with.
    recent: Vec<(String, String)>,
    /// Kept alive while the system shows it.
    menu: Option<Menu>,
    /// Entries for the app, carried out on its next turn.
    pending: Vec<String>,
    /// Something was chosen since the app's last turn.
    used: bool,
}

fn accelerator(shortcut: &str) -> Option<Accelerator> {
    if shortcut.is_empty() { None } else { shortcut.parse().ok() }
}

fn item(id: &str, label: &str, shortcut: &str) -> MenuItem {
    MenuItem::with_id(id, label, true, accelerator(shortcut))
}

/// Every entry's id is its label path, so the choice can be looked up again.
fn fill(into: &Submenu, entries: &[Entry], path: &str, recent: &[(String, String)]) -> muda::Result<()> {
    for entry in entries {
        match entry {
            Entry::Item(label, shortcut, _) => into.append(&item(&format!("{path}/{label}"), label, shortcut))?,
            Entry::Menu(label, children) => {
                let menu = Submenu::new(*label, true);
                fill(&menu, children, &format!("{path}/{label}"), recent)?;
                into.append(&menu)?;
            }
            Entry::Line => into.append(&PredefinedMenuItem::separator())?,
            Entry::Recent => {
                let menu = Submenu::new("Open Recent", !recent.is_empty());
                for (title, file) in recent {
                    menu.append(&item(&format!("recent:{file}"), title, ""))?;
                }
                into.append(&menu)?;
            }
        }
    }
    Ok(())
}

fn build(recent: &[(String, String)]) -> muda::Result<Menu> {
    let bar = Menu::new();
    let application = Submenu::new("Lythos", true);
    application.append(&item(ABOUT, "About Lythos", ""))?;
    application.append(&PredefinedMenuItem::separator())?;
    application.append(&item(SETTINGS, "Settings…", "Cmd+,"))?;
    application.append(&PredefinedMenuItem::separator())?;
    application.append(&PredefinedMenuItem::services(None))?;
    application.append(&PredefinedMenuItem::separator())?;
    application.append(&PredefinedMenuItem::hide(Some("Hide Lythos")))?;
    application.append(&PredefinedMenuItem::hide_others(None))?;
    application.append(&PredefinedMenuItem::show_all(None))?;
    application.append(&PredefinedMenuItem::separator())?;
    // Our own item, so that unsaved changes are asked about.
    application.append(&item(QUIT, "Quit Lythos", "Cmd+Q"))?;
    bar.append(&application)?;
    for (label, entries) in MENUS {
        let menu = Submenu::new(*label, true);
        fill(&menu, entries, label, recent)?;
        bar.append(&menu)?;
    }
    let window = Submenu::new("Window", true);
    window.append(&PredefinedMenuItem::minimize(None))?;
    window.append(&PredefinedMenuItem::maximize(None))?;
    window.append(&PredefinedMenuItem::fullscreen(None))?;
    window.append(&PredefinedMenuItem::separator())?;
    window.append(&PredefinedMenuItem::bring_all_to_front(None))?;
    bar.append(&window)?;
    window.set_as_windows_menu_for_nsapp();
    Ok(bar)
}

/// The entry with this id.
fn find(id: &str) -> Option<Does> {
    fn look(entries: &[Entry], rest: &str) -> Option<Does> {
        entries.iter().find_map(|entry| match entry {
            Entry::Item(label, _, does) if *label == rest => Some(*does),
            Entry::Menu(label, children) => rest.strip_prefix(label).and_then(|r| r.strip_prefix('/')).and_then(|r| look(children, r)),
            _ => None,
        })
    }
    let (top, rest) = id.split_once('/')?;
    MENUS.iter().find(|(label, _)| *label == top).and_then(|(_, entries)| look(entries, rest))
}

fn press(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

impl NativeMenu {
    pub fn new(context: egui::Context) -> NativeMenu {
        let (send, chosen) = channel();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let _ = send.send(event.id.0);
            context.request_repaint();
        }));
        NativeMenu { chosen, recent: Vec::new(), menu: None, pending: Vec::new(), used: false }
    }

    /// Put the bar up, and again when the recent decks change.
    pub fn update(&mut self, app: &LythosApp) {
        let recent = app.recent_decks();
        if self.menu.is_some() && recent == self.recent {
            return;
        }
        match build(&recent) {
            Ok(menu) => {
                menu.init_for_nsapp();
                self.menu = Some(menu);
                self.recent = recent;
            }
            Err(e) => eprintln!("The menu bar could not be built: {e}"),
        }
    }

    /// An entry was chosen (by the menu, or a self-test standing in for it).
    pub fn choose(&mut self, id: &str, raw: &mut egui::RawInput) {
        self.used = true;
        match find(id) {
            Some(Does::Press(modifiers, key)) => raw.events.push(press(key, modifiers)),
            Some(Does::Cut) => raw.events.push(Event::Cut),
            Some(Does::Copy) => raw.events.push(Event::Copy),
            Some(Does::Paste) => {
                let text = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()).unwrap_or_default();
                // The key press first: it is how a picture on the clipboard gets pasted.
                raw.events.push(press(Key::V, Modifiers::COMMAND));
                if !text.is_empty() {
                    raw.events.push(Event::Paste(text));
                }
            }
            Some(Does::Run(action)) => self.pending.push(action.to_owned()),
            // The application menu and the recent decks are their own ids.
            None => self.pending.push(id.to_owned()),
        }
    }

    /// Turn what was chosen since the last frame into input.
    pub fn input(&mut self, raw: &mut egui::RawInput) {
        for id in self.chosen.try_iter().collect::<Vec<_>>() {
            self.choose(&id, raw);
        }
    }

    pub fn act(&mut self, app: &mut LythosApp, ctx: &egui::Context) {
        if std::mem::take(&mut self.used) {
            app.menu_opened();
        }
        for action in self.pending.drain(..) {
            app.menu_action(ctx, &action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_accepts_every_shortcut_and_every_entry_is_found() {
        fn walk(entries: &[Entry], path: &str) {
            for entry in entries {
                match entry {
                    Entry::Item(label, shortcut, does) => {
                        assert!(shortcut.is_empty() || accelerator(shortcut).is_some(), "{shortcut}");
                        assert_eq!(find(&format!("{path}/{label}")), Some(*does), "{path}/{label}");
                    }
                    Entry::Menu(label, children) => walk(children, &format!("{path}/{label}")),
                    Entry::Line | Entry::Recent => {}
                }
            }
        }
        for (label, entries) in MENUS {
            walk(entries, label);
        }
    }
}
