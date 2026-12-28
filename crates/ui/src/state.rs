use crate::theme::Brightness;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Normal,
    Sorter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Strip {
    #[default]
    Timeline,
    Notes,
}

pub const TABS: [&str; 7] = ["File", "Home", "Insert", "Design", "Scene", "Slide Show", "View"];

#[derive(Clone, Debug, Default)]
pub struct CodeDraft {
    pub member: String,
    pub loaded: String,
    pub buf: String,
    /// Byte offset where the next search starts.
    pub pos: usize,
}

impl CodeDraft {
    pub(crate) fn is_dirty(&self) -> bool {
        self.buf != self.loaded
    }
}

#[derive(Clone, Debug)]
pub struct UiState {
    pub brightness: Brightness,
    pub text_colour: Option<String>,
    pub tab: &'static str,
    /// The slides picked in a list, by their first shot's key, and where a range started.
    pub picks: Vec<String>,
    pub pick_anchor: Option<String>,
    pub pane_focus: bool,
    pub view: ViewMode,
    pub strip: Strip,
    pub show_thumbs: bool,
    pub show_strip: bool,
    pub thumbs_width: f32,
    pub strip_height: f32,
    pub ui_scale: f32,
    pub backstage: bool,
    pub pane_tab: usize,
    pub gallery_open: bool,
    pub painter: Option<crate::arrange::Painter>,
    pub backstage_page: crate::backstage::Page,
    pub export: crate::backstage::ExportOpts,
    pub page_title: Option<(u64, String)>,
    /// Stage zoom, 1.0 is fitted.
    pub zoom: Option<f32>,
    pub fit_scale: f32,
    pub card_outline: bool,
    pub safe_margin: bool,
    pub snap_card: bool,
    pub snap_centre: bool,
    pub snap_blocks: bool,
    /// Light, Dark or follow the system: 0, 1, 2.
    pub theme_mode: usize,
    pub sorter_tile: f32,
    /// The shot's clock runs (false: held at the time the timeline set).
    pub playing: bool,
    pub collapsed: std::collections::HashSet<String>,
    pub section_edit: Option<(String, String)>,
    pub pane_hidden: bool,
    pub elements_open: bool,
    pub code_open: bool,
    pub chat_open: bool,
    pub code: CodeDraft,
    pub code_find: String,
    pub code_repl: String,
    pub code_case: bool,
    pub link: Option<String>,
}

impl UiState {
    pub const THEMES: [&'static str; 3] = ["Light", "Dark", "System"];

    pub fn set_theme(&mut self, mode: usize) {
        self.theme_mode = mode;
        match mode {
            0 => self.brightness = Brightness::Light,
            1 => self.brightness = Brightness::Dark,
            _ => {} // Resolved from the system each frame.
        }
    }

    pub(crate) fn toggle_strip(&mut self, strip: Strip) {
        self.show_strip = !(self.show_strip && self.strip == strip);
        self.strip = strip;
    }

    pub(crate) fn zoom_by(&mut self, factor: f32) {
        let next = self.zoom.unwrap_or(self.fit_scale) * factor;
        self.zoom = Some(if factor > 1.0 { next.min(4.0) } else { next.max(0.1) });
    }
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            text_colour: None,
            brightness: Brightness::Light,
            tab: "Home",
            picks: Vec::new(),
            pick_anchor: None,
            pane_focus: false,
            view: ViewMode::Normal,
            strip: Strip::Timeline,
            show_thumbs: true,
            show_strip: true,
            thumbs_width: 262.0,
            strip_height: 66.0,
            ui_scale: 1.0,
            backstage: false,
            pane_tab: 0,
            gallery_open: false,
            painter: None,
            backstage_page: Default::default(),
            export: Default::default(),
            page_title: None,
            zoom: None,
            fit_scale: 1.0,
            card_outline: true,
            safe_margin: false,
            snap_card: true,
            snap_centre: true,
            snap_blocks: true,
            theme_mode: 2,
            sorter_tile: 180.0,
            playing: true,
            collapsed: Default::default(),
            section_edit: None,
            pane_hidden: true,
            elements_open: false,
            code_open: false,
            chat_open: false,
            code: Default::default(),
            code_find: String::new(),
            code_repl: String::new(),
            code_case: false,
            link: None,
        }
    }
}

pub mod size {
    pub const STAGE_MARGIN: f32 = 24.0;
    pub const THUMBS_MIN: f32 = 180.0;
    pub const THUMBS_MAX: f32 = 400.0;
}
