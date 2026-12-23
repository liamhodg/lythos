//! UI-only state: what is shown, not what the deck holds.

use crate::theme::Brightness;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Normal,
    Sorter,
}

/// The bottom strip shows the timeline or the notes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Strip {
    #[default]
    Timeline,
    Notes,
}

/// The ribbon tabs, in order. `File` opens the backstage page.
pub const TABS: [&str; 7] = ["File", "Home", "Insert", "Design", "Scene", "Slide Show", "View"];

#[derive(Clone, Debug, Default)]
pub struct CodeDraft {
    pub member: String,
    pub loaded: String,
    pub buf: String,
    /// Byte offset where the next search starts.
    pub pos: usize,
}

#[derive(Clone, Debug)]
pub struct UiState {
    pub brightness: Brightness,
    /// The text colour last chosen, which the ribbon's button gives again.
    pub text_colour: Option<String>,
    pub tab: &'static str,
    /// The slides picked in a list, by their first shot's key, and where a range started.
    pub picks: Vec<String>,
    pub pick_anchor: Option<String>,
    /// The thumbnail pane was the last thing pressed, so the keys are its.
    pub pane_focus: bool,
    pub view: ViewMode,
    pub strip: Strip,
    pub show_thumbs: bool,
    pub show_strip: bool,
    pub thumbs_width: f32,
    pub strip_height: f32,
    pub ui_scale: f32,
    /// File (backstage) page open.
    pub backstage: bool,
    /// The Format pane's open tab: the block's own, Position or Entrance.
    pub pane_tab: usize,
    /// The box gallery over the stage, and the link field.
    pub gallery_open: bool,
    /// "Copy style" holding a style.
    pub painter: Option<crate::arrange::Painter>,
    /// The File page's open page, and what Export is set to.
    pub backstage_page: crate::backstage::Page,
    pub export: crate::backstage::ExportOpts,
    /// The page title being typed, and the deck it belongs to.
    pub page_title: Option<(u64, String)>,
    /// Stage zoom, 1.0 is fitted.
    pub zoom: Option<f32>,
    /// The fitted scale of the stage in the window, set when it is drawn.
    pub fit_scale: f32,
    pub card_outline: bool,
    pub safe_margin: bool,
    pub snap_card: bool,
    pub snap_centre: bool,
    pub snap_blocks: bool,
    /// Light, Dark or follow the system: 0, 1, 2.
    pub theme_mode: usize,
    /// Tile width in the shot sorter.
    pub sorter_tile: f32,
    /// The shot's clock runs (false: held at the time the timeline set).
    pub playing: bool,
    /// Thumbnail sections folded away.
    pub collapsed: std::collections::HashSet<String>,
    /// A section name being edited in the panel: the name it had and the text so far.
    pub section_edit: Option<(String, String)>,
    /// The Format pane is hidden even though something is selected.
    pub pane_hidden: bool,
    /// The 3D Elements sidebar is open.
    pub elements_open: bool,
    /// The Code sidebar is open.
    pub code_open: bool,
    /// The chat sidebar is open.
    pub chat_open: bool,
    pub code: CodeDraft,
    pub code_find: String,
    pub code_repl: String,
    pub code_case: bool,
    pub link: Option<String>,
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

/// Window region sizes, in logical pixels.
pub mod size {
    pub const TITLE_BAR: f32 = 38.0;
    pub const TAB_ROW: f32 = 34.0;
    pub const RIBBON: f32 = 84.0;
    pub const STATUS_BAR: f32 = 28.0;
    pub const STAGE_MARGIN: f32 = 24.0;
    pub const THUMBS_MIN: f32 = 180.0;
    pub const THUMBS_MAX: f32 = 400.0;
}
