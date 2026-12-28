use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cef::*;
use lythos_archive::Archive;
use lythos_ui::stage::{Frame, KeyMods, PageId, PageRole, StageHost, StageInput, StageKey, StageSize};

use crate::gpu::{Gpu, GpuFrame};
use crate::osr::{DeckClientBuilder, FrameBuf, Osr};
use crate::scheme;

struct Page {
    browser: cef::Browser,
    osr: Osr,
    doc: u64,
    role: &'static str,
    load: u64,
}

#[derive(Default)]
pub struct CefStage {
    pages: HashMap<PageId, Page>,
    next: u64,
    gpu: Option<Gpu>,
}

impl CefStage {
    /// Call after [`crate::boot`] returned `Boot::Browser`.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn share_frames(&mut self, device: lythos_ui::wgpu::Device, queue: lythos_ui::wgpu::Queue) {
        let gpu = Gpu { device, queue };
        self.gpu = (std::env::var_os("LYTHOS_CPU_FRAMES").is_none() && gpu.supported()).then_some(gpu);
    }

    fn host(&self, page: PageId) -> Option<BrowserHost> {
        self.pages.get(&page).and_then(|p| p.browser.host())
    }
}

fn view_of(size: StageSize) -> (i32, i32, f32) {
    (i32::try_from(size.w).unwrap_or(1600), i32::try_from(size.h).unwrap_or(900), size.scale)
}

impl StageHost for CefStage {
    fn open(&mut self, doc: u64, archive: &Archive, role: PageRole, size: StageSize) -> Result<PageId, String> {
        let id = PageId(self.next + 1);
        // Export uses a private origin. Updates to a live page must never replace
        // its scripts or media while resources are still being loaded.
        let doc = if role == PageRole::Export { u64::MAX - id.0 } else { doc };
        scheme::publish(doc, archive.clone());
        let role_name = match role {
            PageRole::Live => "live",
            PageRole::Thumb => "thumb",
            PageRole::Export => "export",
        };
        // Thumbnails and export read every pixel, so only the page being looked at shares.
        let gpu = self.gpu.clone().filter(|_| role == PageRole::Live).map(GpuFrame::new);
        let shared = i32::from(gpu.is_some());
        let osr = Osr {
            frame: Arc::new(Mutex::new(FrameBuf::default())),
            view: Arc::new(Mutex::new(view_of(size))),
            gpu,
        };
        let window_info =
            WindowInfo { windowless_rendering_enabled: 1, shared_texture_enabled: shared, ..Default::default() };
        // Every page runs at the full rate: a thumbnail waits for four animation frames and two
        // paints per shot, so a slow page makes 31 thumbnails take 31 times as long.
        let settings = BrowserSettings { windowless_frame_rate: 60, ..Default::default() };
        let mut client = DeckClientBuilder::build(osr.clone());
        let browser = browser_host_create_browser_sync(
            Some(&window_info),
            Some(&mut client),
            Some(&scheme::url_for(doc, id.0, role_name).as_str().into()),
            Some(&settings),
            None,
            None,
        )
        .ok_or_else(|| {
            if !self.pages.values().any(|p| p.doc == doc) {
                scheme::retire(doc);
            }
            "Chromium refused to create a page".to_owned()
        })?;
        // Only the page being edited has the keyboard. A second page (the thumbnails, an export)
        // that took it would blur the live page and send its caret to the end of the text.
        if let Some(h) = browser.host() {
            h.set_focus(i32::from(role == PageRole::Live));
        }
        self.next += 1;
        self.pages.insert(id, Page { browser, osr, doc, role: role_name, load: id.0 });
        Ok(id)
    }

    fn close(&mut self, page: PageId) {
        let Some(p) = self.pages.remove(&page) else { return };
        if let Some(h) = p.browser.host() {
            h.close_browser(1);
        }
        if !self.pages.values().any(|q| q.doc == p.doc) {
            scheme::retire(p.doc);
        }
    }

    fn set_frame_rate(&mut self, page: PageId, fps: u32) {
        if let Some(h) = self.host(page) {
            h.set_windowless_frame_rate(i32::try_from(fps).unwrap_or(60));
        }
    }

    fn take_crashes(&mut self) -> Vec<std::time::Instant> {
        crate::osr::take_crashes()
    }

    fn set_active(&mut self, page: PageId, on: bool) {
        if let Some(h) = self.host(page) {
            h.was_hidden(i32::from(!on));
        }
    }

    fn resize(&mut self, page: PageId, size: StageSize) {
        self.present_frame(page, false);
        if let Some(p) = self.pages.get(&page) {
            *p.osr.view.lock().unwrap_or_else(|e| e.into_inner()) = view_of(size);
        }
        if let Some(h) = self.host(page) {
            // The device scale factor comes from screen_info, which is only asked again on this.
            h.notify_screen_info_changed();
            h.was_resized();
        }
    }

    fn present_frame(&mut self, page: PageId, playing: bool) {
        if let Some(gpu) = self.pages.get(&page).and_then(|p| p.osr.gpu.as_ref()) {
            gpu.lock().unwrap_or_else(|e| e.into_inner()).present(playing);
        }
    }

    fn with_frame(&self, page: PageId, f: &mut dyn FnMut(Frame<'_>)) {
        let Some(p) = self.pages.get(&page) else { return };
        let mut buf = p.osr.frame.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(gpu) = &p.osr.gpu {
            gpu.lock().unwrap_or_else(|e| e.into_inner()).read_back(&mut buf);
        }
        if buf.w > 0 && !buf.bgra.is_empty() {
            f(Frame { w: buf.w, h: buf.h, bgra: &buf.bgra, generation: buf.generation });
        }
    }

    fn frame_info(&self, page: PageId) -> Option<(u64, u32, u32)> {
        let p = self.pages.get(&page)?;
        if let Some(gpu) = &p.osr.gpu {
            let g = gpu.lock().unwrap_or_else(|e| e.into_inner());
            return g.current().map(|(generation, t)| (generation, t.width(), t.height()));
        }
        let buf = p.osr.frame.lock().unwrap_or_else(|e| e.into_inner());
        (buf.w > 0).then_some((buf.generation, buf.w, buf.h))
    }

    fn gpu_frame(&self, page: PageId) -> Option<lythos_ui::wgpu::Texture> {
        let gpu = self.pages.get(&page)?.osr.gpu.as_ref()?;
        gpu.lock().unwrap_or_else(|e| e.into_inner()).current().map(|(_, texture)| texture.clone())
    }

    fn take_dirty(&mut self, page: PageId) -> Option<[u32; 4]> {
        self.pages.get(&page)?.osr.frame.lock().unwrap_or_else(|e| e.into_inner()).dirty.take()
    }

    fn input(&mut self, page: PageId, event: StageInput) {
        let Some(host) = self.host(page) else { return };
        match event {
            StageInput::PointerMove { x, y, left_down } => {
                host.send_mouse_move_event(
                    Some(&MouseEvent { x, y, modifiers: if left_down { EVENT_LEFT_MOUSE } else { 0 } }),
                    0,
                );
            }
            StageInput::PointerLeave => {
                host.send_mouse_move_event(Some(&MouseEvent { x: 0, y: 0, modifiers: 0 }), 1)
            }
            StageInput::PointerButton { x, y, down, clicks } => host.send_mouse_click_event(
                Some(&MouseEvent { x, y, modifiers: 0 }),
                MouseButtonType::LEFT,
                i32::from(!down),
                i32::from(clicks.max(1)),
            ),
            StageInput::Wheel { x, y, dx, dy } => {
                host.send_mouse_wheel_event(Some(&MouseEvent { x, y, modifiers: 0 }), dx, dy)
            }
            StageInput::Focus(on) => host.set_focus(i32::from(on)),
            StageInput::Key { key, down, mods } => send_key(&host, key, down, mods),
            StageInput::Text(t) => send_text(&host, &t),
            StageInput::Preedit(t) => {
                if t.is_empty() {
                    host.ime_cancel_composition();
                } else {
                    let len = u32::try_from(t.encode_utf16().count()).unwrap_or(0);
                    let underline = CompositionUnderline {
                        size: std::mem::size_of::<sys::cef_composition_underline_t>(),
                        range: Range { from: 0, to: len },
                        color: 0,
                        background_color: 0,
                        thick: 0,
                        style: CompositionUnderlineStyle::SOLID,
                    };
                    // An invalid replacement range means "at the composition".
                    let none = Range { from: u32::MAX, to: u32::MAX };
                    host.ime_set_composition(
                        Some(&t.as_str().into()),
                        Some(&[underline]),
                        Some(&none),
                        Some(&Range { from: len, to: len }),
                    );
                }
            }
            StageInput::ImeCommit(t) => {
                let none = Range { from: u32::MAX, to: u32::MAX };
                host.ime_commit_text(Some(&t.as_str().into()), Some(&none), 0);
            }
        }
    }

    fn update(&mut self, doc: u64, archive: &Archive) {
        scheme::publish(doc, archive.clone());
    }

    fn reload(&mut self, page: PageId) {
        self.present_frame(page, false);
        // Keep the browser and its textures, but retire the old bridge address.
        if let Some(p) = self.pages.get_mut(&page)
            && let Some(frame) = p.browser.main_frame()
        {
            self.next += 1;
            p.load = self.next;
            let mut url = scheme::url_for(p.doc, p.load, p.role);
            // The player's fragment records the shot to resume after an edit.
            if let Some((_, shot)) = CefString::from(&frame.url()).to_string().split_once('#') {
                url.truncate(url.find('#').unwrap_or(url.len()));
                url.push('#');
                url.push_str(shot);
            }
            frame.load_url(Some(&url.as_str().into()));
        }
    }

    fn send(&mut self, page: PageId, msg: &lythos_ui::bridge::StageCommand<'_>) {
        let Some(frame) = self.pages.get(&page).and_then(|p| p.browser.main_frame()) else {
            return;
        };
        let wire = msg.wire();
        let code = format!("window.__lysShim && window.__lysShim.recv({wire})");
        frame.execute_java_script(Some(&code.as_str().into()), Some(&"lys://host".into()), 0);
    }

    fn drain(&mut self) -> Vec<(PageId, serde_json::Value)> {
        scheme::drain_inbox()
            .into_iter()
            .filter_map(|m| {
                let load = m.get("page")?.as_u64()?;
                let (&id, _) = self.pages.iter().find(|(_, page)| page.load == load)?;
                Some((id, m))
            })
            .collect()
    }

    fn pump(&mut self) {
        do_message_loop_work();
    }
}

/// A key's Windows virtual-key code, macOS key code and the character AppKit reports for it
/// (function keys use the private-use NS*FunctionKey values).
fn codes(key: StageKey) -> (i32, i32, u16) {
    match key {
        StageKey::Right => (0x27, 124, 0xF703),
        StageKey::Left => (0x25, 123, 0xF702),
        StageKey::Space => (0x20, 49, u16::from(b' ')),
        StageKey::Enter => (0x0D, 36, u16::from(b'\r')),
        StageKey::F => (0x46, 3, u16::from(b'f')),
        StageKey::Home => (0x24, 115, 0xF729),
        StageKey::End => (0x23, 119, 0xF72B),
        StageKey::Escape => (0x1B, 53, 0x1B),
        StageKey::PageDown => (0x22, 121, 0xF72D),
        StageKey::PageUp => (0x21, 116, 0xF72C),
        StageKey::Backspace => (0x08, 51, 0x7F),
        StageKey::Delete => (0x2E, 117, 0xF728),
        StageKey::Up => (0x26, 126, 0xF700),
        StageKey::Down => (0x28, 125, 0xF701),
        StageKey::Tab => (0x09, 48, 0x09),
    }
}

const EVENT_SHIFT: u32 = 1 << 1;
const EVENT_CONTROL: u32 = 1 << 2;
const EVENT_ALT: u32 = 1 << 3;
const EVENT_LEFT_MOUSE: u32 = 1 << 4;
const EVENT_COMMAND: u32 = 1 << 7;

fn flags(m: KeyMods) -> u32 {
    [(m.shift, EVENT_SHIFT), (m.ctrl, EVENT_CONTROL), (m.alt, EVENT_ALT), (m.command, EVENT_COMMAND)]
        .iter()
        .filter(|(on, _)| *on)
        .fold(0, |a, (_, f)| a | f)
}

/// Typed characters arrive as character events, one per UTF-16 unit.
fn send_text(host: &BrowserHost, text: &str) {
    for unit in text.encode_utf16() {
        host.send_key_event(Some(&KeyEvent {
            size: std::mem::size_of::<sys::cef_key_event_t>(),
            type_: KeyEventType::CHAR,
            modifiers: 0,
            windows_key_code: i32::from(unit),
            native_key_code: 0,
            is_system_key: 0,
            character: unit,
            unmodified_character: unit,
            focus_on_editable_field: 1,
        }));
    }
}

fn send_key(host: &BrowserHost, key: StageKey, down: bool, mods: KeyMods) {
    let (vk, mac, appkit_ch) = codes(key);
    let native = if cfg!(target_os = "macos") { mac } else { 0 };
    let ch = if cfg!(target_os = "macos") || appkit_ch < 0xF700 { appkit_ch } else { 0 };
    let mk = |type_: KeyEventType| KeyEvent {
        size: std::mem::size_of::<sys::cef_key_event_t>(),
        type_,
        modifiers: flags(mods),
        windows_key_code: vk,
        native_key_code: native,
        is_system_key: 0,
        character: ch,
        unmodified_character: ch,
        focus_on_editable_field: 0,
    };
    if down {
        host.send_key_event(Some(&mk(KeyEventType::RAWKEYDOWN)));
        if ch > 0 && ch < 0xF700 && !mods.ctrl && !mods.command && !mods.alt {
            host.send_key_event(Some(&mk(KeyEventType::CHAR)));
        }
    } else {
        host.send_key_event(Some(&mk(KeyEventType::KEYUP)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stage_key_has_distinct_codes() {
        use StageKey::*;
        let keys =
            [Right, Left, Space, Enter, F, Home, End, Escape, PageDown, PageUp, Backspace, Delete, Up, Down, Tab];
        let mut vks: Vec<_> = keys.iter().map(|k| codes(*k).0).collect();
        vks.sort_unstable();
        vks.dedup();
        assert_eq!(vks.len(), keys.len());
    }

    #[test]
    fn modifier_flags_combine_into_cef_bits() {
        assert_eq!(flags(KeyMods::default()), 0);
        assert_eq!(
            flags(KeyMods { shift: true, command: true, ..Default::default() }),
            EVENT_SHIFT | EVENT_COMMAND
        );
        assert_eq!(flags(KeyMods { ctrl: true, alt: true, ..Default::default() }), EVENT_CONTROL | EVENT_ALT);
    }

    #[test]
    fn view_keeps_size_and_scale() {
        assert_eq!(view_of(StageSize { w: 1600, h: 900, scale: 2.0 }), (1600, 900, 2.0));
    }
}
