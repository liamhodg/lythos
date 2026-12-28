use lythos_archive::Archive;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StageSize {
    pub w: u32,
    pub h: u32,
    pub scale: f32,
}

impl StageSize {
    pub(crate) fn point(self, rect: egui::Rect, p: egui::Pos2) -> (f64, f64) {
        (
            f64::from((p.x - rect.min.x) / rect.width() * self.w as f32),
            f64::from((p.y - rect.min.y) / rect.height() * self.h as f32),
        )
    }

    pub(crate) fn dimensions(self) -> lythos_engine::StageDimensions {
        lythos_engine::StageDimensions { w: f64::from(self.w), h: f64::from(self.h) }
    }
}

impl Default for StageSize {
    fn default() -> Self {
        StageSize { w: 1600, h: 900, scale: 2.0 }
    }
}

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
    Text(String),
    /// Text an input method is composing. Empty means the composition was dismissed.
    Preedit(String),
    ImeCommit(String),
    Focus(bool),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Cmd on macOS.
    pub command: bool,
}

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

pub trait StageHost {
    /// Open the deck held in `archive`. All pages of one deck load the same in-memory archive.
    fn open(&mut self, doc: u64, archive: &Archive, role: PageRole, size: StageSize) -> Result<PageId, String>;
    fn close(&mut self, page: PageId);
    fn resize(&mut self, page: PageId, size: StageSize);
    /// All frame accessors must agree on the frame selected for this tick.
    fn present_frame(&mut self, _page: PageId, _playing: bool) {}
    /// The frame is borrowed only for this callback. Avoid GPU readback by using
    /// [`Self::gpu_frame`] to draw and [`Self::frame_info`] to track changes.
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
    fn send(&mut self, page: PageId, msg: &crate::bridge::StageCommand<'_>);
    fn drain(&mut self) -> Vec<(PageId, serde_json::Value)>;
    fn pump(&mut self);
    fn set_frame_rate(&mut self, _page: PageId, _fps: u32) {}
    /// Times at which a page's renderer or GPU process crashed since the last call.
    fn take_crashes(&mut self) -> Vec<std::time::Instant> {
        Vec::new()
    }
    /// Let a page render (`true`) or stop it, animation frames included (`false`). The thumbnail
    /// page works for a fraction of a second per shot and must not compete with the live one.
    fn set_active(&mut self, _page: PageId, _on: bool) {}
    fn last_error(&self) -> Option<String> {
        None
    }
}

#[derive(Default)]
pub struct NullLog {
    pub inputs: Vec<StageInput>,
    pub sent: Vec<serde_json::Value>,
    pub inbound: Vec<(PageId, serde_json::Value)>,
    pub crashes: Vec<std::time::Instant>,
    pub opened: Vec<(u64, PageRole, StageSize)>,
    pub closed: Vec<PageId>,
    /// `(doc, member count)` for each archive published, and the pages reloaded.
    pub updated: Vec<(u64, usize)>,
    pub reloaded: Vec<PageId>,
    pub presentation: Option<(PageId, bool)>,
    pub paints: u64,
}

#[derive(Default)]
pub struct NullStage {
    next: u64,
    pub log: std::rc::Rc<std::cell::RefCell<NullLog>>,
    sizes: std::collections::HashMap<PageId, StageSize>,
    frame: Vec<u8>,
    dirty: bool,
}

impl NullStage {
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
        let pixels =
            (w as usize).checked_mul(h as usize).filter(|n| *n <= 64 * 1024 * 1024).ok_or("Stage too large")?;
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
            if let Some(bgra) = (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
                .and_then(|n| self.frame.get(..n))
            {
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
    fn send(&mut self, _: PageId, msg: &crate::bridge::StageCommand<'_>) {
        self.log.borrow_mut().sent.push(msg.wire());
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
