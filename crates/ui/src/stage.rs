//! The stage: the running deck, drawn by a browser engine behind the [`StageHost`] trait. The UI only ever sees finished frames, so menus, handles and guides are
//! drawn by egui on top of them.

use lythos_archive::Archive;

/// Stage size in stage pixels (a deck's reference size) and the device scale factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StageSize {
    pub w: u32,
    pub h: u32,
    pub scale: f32,
}

impl Default for StageSize {
    fn default() -> Self {
        StageSize { w: 1600, h: 900, scale: 2.0 }
    }
}

/// Why a page exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageRole {
    Live,
    Thumb,
    Export,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PageId(pub u64);

/// The displayed frame of a page: BGRA, premultiplied, with a generation counter that
/// rises on every paint. What changed since the last [`StageHost::take_dirty`] is reported there.
pub struct Frame<'a> {
    pub w: u32,
    pub h: u32,
    pub bgra: &'a [u8],
    pub generation: u64,
}

/// Pointer and key input in stage pixels, already hit-tested by the UI as belonging to the stage.
#[derive(Clone, Debug, PartialEq)]
pub enum StageInput {
    PointerMove {
        x: i32,
        y: i32,
        left_down: bool,
    },
    PointerLeave,
    PointerButton {
        x: i32,
        y: i32,
        down: bool,
        clicks: u8,
    },
    Wheel {
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    },
    Key {
        key: StageKey,
        down: bool,
        mods: KeyMods,
    },
    /// Typed characters, as the page's text editing receives them.
    Text(String),
    /// Text an input method is composing. Empty means the composition was dismissed.
    Preedit(String),
    /// An input method's final text, which replaces the composition.
    ImeCommit(String),
    Focus(bool),
}

/// Modifier keys held with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Cmd on macOS.
    pub command: bool,
}

/// The keys a deck understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageKey {
    Right,
    Left,
    Space,
    Enter,
    F,
    Home,
    End,
    Escape,
    PageDown,
    PageUp,
    Backspace,
    Delete,
    Up,
    Down,
    Tab,
}

/// `lythos-ui` talks to the stage only through this trait. A second implementation (a child
/// webview, say) can replace the browser without touching the interface.
pub trait StageHost {
    /// Open the deck held in `archive`. All pages of one deck load the same in-memory archive.
    fn open(&mut self, doc: u64, archive: &Archive, role: PageRole, size: StageSize) -> Result<PageId, String>;
    fn close(&mut self, page: PageId);
    fn resize(&mut self, page: PageId, size: StageSize);
    /// Select the frame to draw after pumping the browser. During playback a
    /// host may reserve one extra paint for the next tick. All frame accessors
    /// must agree on the selected frame.
    fn present_frame(&mut self, _page: PageId, _playing: bool) {}
    /// Call `f` with the displayed frame, if there is one. The frame is borrowed for the
    /// call only: a browser paints from another thread into the buffer it comes from.
    /// For a page whose frames stay on the GPU this reads the pixels back, which is slow: use
    /// [`Self::gpu_frame`] to draw it and [`Self::frame_info`] to watch it.
    fn with_frame(&self, page: PageId, f: &mut dyn FnMut(Frame<'_>));
    /// The displayed frame's generation and size, without its pixels.
    fn frame_info(&self, page: PageId) -> Option<(u64, u32, u32)> {
        let mut out = None;
        self.with_frame(page, &mut |f| out = Some((f.generation, f.w, f.h)));
        out
    }
    /// The page's frame as a `Bgra8Unorm` texture, if its frames are received on the GPU.
    /// The host may alternate textures during playback.
    fn gpu_frame(&self, _page: PageId) -> Option<egui_wgpu::wgpu::Texture> {
        None
    }
    /// The rectangle `[x0, y0, x1, y1]` of the frame that changed since the last call.
    fn take_dirty(&mut self, page: PageId) -> Option<[u32; 4]>;
    fn input(&mut self, page: PageId, event: StageInput);
    /// Publish a changed archive for `doc`; pages see it on their next request or reload.
    fn update(&mut self, doc: u64, archive: &Archive);
    /// Reload a page from the archive, keeping its shot (the URL's hash holds it).
    fn reload(&mut self, page: PageId);
    /// Send a bridge message to a page.
    fn send(&mut self, page: PageId, msg: &serde_json::Value);
    /// The bridge messages pages posted since the last call (page to host).
    fn drain(&mut self) -> Vec<(PageId, serde_json::Value)>;
    /// Give the browser engine its turn; called once per UI frame.
    fn pump(&mut self);
    /// How many frames a second the page may paint (10 while a shot only waits, 60 otherwise).
    fn set_frame_rate(&mut self, _page: PageId, _fps: u32) {}
    /// Times at which a page's renderer or GPU process crashed since the last call.
    fn take_crashes(&mut self) -> Vec<std::time::Instant> {
        Vec::new()
    }
    /// Let a page render (`true`) or stop it, animation frames included (`false`). The thumbnail
    /// page works for a fraction of a second per shot and must not compete with the live one.
    fn set_active(&mut self, _page: PageId, _on: bool) {}
    /// Text of the last script error from a page, if one arrived.
    fn last_error(&self) -> Option<String> {
        None
    }
}

/// What a [`NullStage`] saw and has been told to deliver; tests keep a handle to it.
#[derive(Default)]
pub struct NullLog {
    pub inputs: Vec<StageInput>,
    /// Bridge messages the host sent.
    pub sent: Vec<serde_json::Value>,
    /// Messages a test wants delivered on the next `drain`.
    pub inbound: Vec<(PageId, serde_json::Value)>,
    /// Crashes a test wants reported on the next `take_crashes`.
    pub crashes: Vec<std::time::Instant>,
    pub opened: Vec<(u64, PageRole, StageSize)>,
    pub closed: Vec<PageId>,
    /// `(doc, member count)` for each archive published, and the pages reloaded.
    pub updated: Vec<(u64, usize)>,
    pub reloaded: Vec<PageId>,
    /// The last live page and whether it is presenting moving frames.
    pub presentation: Option<(PageId, bool)>,
    /// Paints so far: every `pump` is one, so frames get fresh generations like a browser's.
    pub paints: u64,
}

/// A stage with no browser behind it: a flat cream frame that records what it is given. Used by
/// tests and when the engine could not start.
#[derive(Default)]
pub struct NullStage {
    next: u64,
    pub log: std::rc::Rc<std::cell::RefCell<NullLog>>,
    sizes: std::collections::HashMap<PageId, StageSize>,
    frame: Vec<u8>,
    dirty: bool,
}

impl NullStage {
    /// A stage whose log the caller keeps.
    pub fn with_log(log: std::rc::Rc<std::cell::RefCell<NullLog>>) -> Self {
        NullStage { log, ..Default::default() }
    }
}

impl StageHost for NullStage {
    fn open(&mut self, doc: u64, _: &Archive, role: PageRole, size: StageSize) -> Result<PageId, String> {
        self.next += 1;
        let id = PageId(self.next);
        self.log.borrow_mut().opened.push((doc, role, size));
        let (w, h) = ((size.w as f32 * size.scale) as u32, (size.h as f32 * size.scale) as u32);
        let pixels = (w as usize).checked_mul(h as usize).filter(|n| *n <= 64 * 1024 * 1024).ok_or("Stage too large")?;
        if self.frame.len() / 4 < pixels {
            self.frame = [0xDB, 0xEA, 0xF1, 0xFF].repeat(pixels);
        }
        self.sizes.insert(id, size);
        self.dirty = true;
        Ok(id)
    }
    fn close(&mut self, page: PageId) {
        self.sizes.remove(&page);
        self.log.borrow_mut().closed.push(page);
    }
    fn resize(&mut self, page: PageId, size: StageSize) {
        self.sizes.insert(page, size);
    }
    fn present_frame(&mut self, page: PageId, playing: bool) {
        self.log.borrow_mut().presentation = Some((page, playing));
    }
    fn with_frame(&self, page: PageId, f: &mut dyn FnMut(Frame<'_>)) {
        if let (Some(s), false) = (self.sizes.get(&page), self.frame.is_empty()) {
            let (w, h) = ((s.w as f32 * s.scale) as u32, (s.h as f32 * s.scale) as u32);
            if let Some(bgra) = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)).and_then(|n| self.frame.get(..n)) {
                f(Frame { w, h, bgra, generation: 1 + self.log.borrow().paints });
            }
        }
    }
    fn take_dirty(&mut self, page: PageId) -> Option<[u32; 4]> {
        let s = self.sizes.get(&page)?;
        let (w, h) = ((s.w as f32 * s.scale) as u32, (s.h as f32 * s.scale) as u32);
        std::mem::take(&mut self.dirty).then_some([0, 0, w, h])
    }
    fn input(&mut self, _: PageId, e: StageInput) {
        self.log.borrow_mut().inputs.push(e);
    }
    fn update(&mut self, doc: u64, archive: &Archive) {
        self.log.borrow_mut().updated.push((doc, archive.len()));
    }
    fn reload(&mut self, page: PageId) {
        self.log.borrow_mut().reloaded.push(page);
    }
    fn send(&mut self, _: PageId, msg: &serde_json::Value) {
        self.log.borrow_mut().sent.push(msg.clone());
    }
    fn drain(&mut self) -> Vec<(PageId, serde_json::Value)> {
        std::mem::take(&mut self.log.borrow_mut().inbound)
    }
    fn take_crashes(&mut self) -> Vec<std::time::Instant> {
        std::mem::take(&mut self.log.borrow_mut().crashes)
    }
    fn pump(&mut self) {
        self.log.borrow_mut().paints += 1;
    }
}
