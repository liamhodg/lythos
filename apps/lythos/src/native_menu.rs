//! The Mac's menu bar, built from [`lythos_ui::menu`]. The system takes a menu shortcut before
//! the window sees it, so entries that stand for keys are put back as those keys.

use std::sync::mpsc::{Receiver, channel};

use egui::{Event, Key, Modifiers};
use lythos_ui::LythosApp;
use lythos_ui::menu::{ABOUT, Entry, MENUS, QUIT, SETTINGS, replay_key, shortcut};
use muda::accelerator::Accelerator;
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

pub struct NativeMenu {
    chosen: Receiver<String>,
    recent: Vec<(String, String)>,
    /// Kept alive while the system shows it.
    menu: Option<Menu>,
    pending: Vec<String>,
    used: bool,
}

fn item(id: &str, label: &str) -> MenuItem {
    let accelerator = shortcut(id).and_then(|key| key.parse::<Accelerator>().ok());
    MenuItem::with_id(id, label, true, accelerator)
}

fn fill(into: &Submenu, entries: &[Entry], recent: &[(String, String)]) -> muda::Result<()> {
    for entry in entries {
        match *entry {
            Entry::Command(id) => {
                if let Some(spec) = lythos_engine::find_command(id) {
                    into.append(&item(id, spec.label))?;
                }
            }
            Entry::Item(id, label) => into.append(&item(id, label))?,
            Entry::Menu(label, children) => {
                let menu = Submenu::new(label, true);
                fill(&menu, children, recent)?;
                into.append(&menu)?;
            }
            Entry::Line => into.append(&PredefinedMenuItem::separator())?,
            Entry::Recent => {
                let menu = Submenu::new("Open Recent", !recent.is_empty());
                for (title, file) in recent {
                    menu.append(&item(&format!("recent:{file}"), title))?;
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
    application.append(&item(ABOUT, "About Lythos"))?;
    application.append(&PredefinedMenuItem::separator())?;
    application.append(&item(SETTINGS, "Settings…"))?;
    application.append(&PredefinedMenuItem::separator())?;
    application.append(&PredefinedMenuItem::services(None))?;
    application.append(&PredefinedMenuItem::separator())?;
    application.append(&PredefinedMenuItem::hide(Some("Hide Lythos")))?;
    application.append(&PredefinedMenuItem::hide_others(None))?;
    application.append(&PredefinedMenuItem::show_all(None))?;
    application.append(&PredefinedMenuItem::separator())?;
    // Our own item, so that unsaved changes are asked about.
    application.append(&item(QUIT, "Quit Lythos"))?;
    bar.append(&application)?;
    for (label, entries) in MENUS {
        let menu = Submenu::new(*label, true);
        fill(&menu, entries, recent)?;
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

    pub fn input(&mut self, raw: &mut egui::RawInput) {
        for id in self.chosen.try_iter() {
            self.used = true;
            match id.as_str() {
                "edit.cut" => raw.events.push(Event::Cut),
                "edit.copy" => raw.events.push(Event::Copy),
                "edit.paste" => {
                    let text =
                        arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()).unwrap_or_default();
                    raw.events.push(press(Key::V, Modifiers::COMMAND));
                    if !text.is_empty() {
                        raw.events.push(Event::Paste(text));
                    }
                }
                _ => match replay_key(&id) {
                    Some(key) => raw.events.push(press(key.logical_key, key.modifiers)),
                    None => self.pending.push(id),
                },
            }
        }
    }

    pub fn act(&mut self, app: &mut LythosApp, ctx: &egui::Context) {
        if std::mem::take(&mut self.used) {
            app.palette = None;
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
    fn the_system_accepts_every_shortcut() {
        fn walk(entries: &[Entry]) {
            for entry in entries {
                match *entry {
                    Entry::Command(id) | Entry::Item(id, _) => {
                        if let Some(key) = shortcut(id) {
                            assert!(key.parse::<Accelerator>().is_ok(), "{key}");
                        }
                    }
                    Entry::Menu(_, children) => walk(children),
                    Entry::Line | Entry::Recent => {}
                }
            }
        }
        for (_, entries) in MENUS {
            walk(entries);
        }
    }
}
