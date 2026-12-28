//! Install once, run [`LythosApp::before_input`] in `raw_input_hook`, [`LythosApp::close_path`]
//! last in `logic`, and [`before_ui`] first in `ui`.

use std::sync::Arc;

use craft_host::target::ShellInfo;
use craft_host::{AppInfo, Host};
use craft_keymap::{Chord, Key, Mods};
use craft_ui::fonts::{I18nScripts, SystemFonts, UiFonts};
use craft_ui::runtime::env::{RootEnv, Scale};
use craft_ui::runtime::focus::{self, EditSet, KeepKeys, KeyUse};
use craft_ui::runtime::frame::{FrameInput, FrameOutput};
use craft_ui::runtime::keys::{Intent, with_window_intents};
use craft_ui::shell::embed::{self, CloseDecision};

use crate::app::{Dialog, LythosApp};

#[cfg(not(target_arch = "wasm32"))]
pub use craft_ui::shell::embed::before_ui;

static SCRIPTS: I18nScripts = I18nScripts;

/// The runtime's first font stack: egui's bundled faces and no installed system fonts. Lythos's own definitions
/// (`theme::install_fonts_with`, in the first UI pass) replace it before anything is drawn.
fn ui_fonts() -> UiFonts<'static> {
    UiFonts::new(&SCRIPTS).system_fonts(SystemFonts::Off)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn install(ctx: &egui::Context, forced_x11: bool) -> Result<(), String> {
    use craft_host::target::Backend;
    let backend = if forced_x11 { Backend::X11 } else { Backend::from_env() };
    let spec = craft_ui::InstallSpec::new(
        ShellInfo::default().backend(backend),
        Arc::new(craft_window::system::SystemWindows),
    )
    .app_id("app.lythos.Lythos");
    embed::install(ctx, spec, &ui_fonts())
        .map(drop)
        .map_err(|error| format!("the UI runtime could not be installed: {error}"))
}

pub(crate) fn host() -> Arc<Host> {
    Arc::new(Host::builder(AppInfo { id: "lythos", name: "Lythos", version: env!("CARGO_PKG_VERSION") }).build())
}

impl LythosApp {
    pub fn before_input(&mut self, ctx: &egui::Context) {
        embed::before_input(ctx, |output| self.frame_input(output));
    }

    fn frame_input(&mut self, _output: FrameOutput) -> FrameInput {
        let mode = if self.ui.brightness == crate::theme::Brightness::Dark {
            craft_theme::Mode::Dark
        } else {
            craft_theme::Mode::Light
        };
        // The slide show and the canvas read Ctrl/Cmd+wheel themselves, so a smooth Ctrl+wheel stays a wheel event.
        let root =
            RootEnv::new().mode(mode).scale(Scale::new(self.ui.ui_scale.clamp(0.5, 3.0))).ctrl_wheel_pinch(false);
        FrameInput::new(root).host(Arc::clone(&self.framework_host))
    }

    pub fn close_path(&mut self, ctx: &egui::Context) {
        embed::logic(ctx, || {
            if !self.quit_confirmed && !self.commit_drafts() {
                return CloseDecision::Hold;
            }
            if self.session.saves_pending() {
                self.docs.close_when_idle = true;
                return CloseDecision::Hold;
            }
            if self.quit_confirmed || !self.has_unsaved_documents() {
                return CloseDecision::Close;
            }
            if self.dialog != Some(Dialog::Quit) {
                self.dialog = Some(Dialog::Quit);
            }
            CloseDecision::Hold
        });
    }
}

/// Alt+1 to Alt+9, reserved so the runtime's Alt+numpad code entry leaves them to Lythos's shortcuts.
const QUICK_ACCESS_KEYS: [Chord; 9] = [
    Chord::new(Mods::ALT, Key::Num1),
    Chord::new(Mods::ALT, Key::Num2),
    Chord::new(Mods::ALT, Key::Num3),
    Chord::new(Mods::ALT, Key::Num4),
    Chord::new(Mods::ALT, Key::Num5),
    Chord::new(Mods::ALT, Key::Num6),
    Chord::new(Mods::ALT, Key::Num7),
    Chord::new(Mods::ALT, Key::Num8),
    Chord::new(Mods::ALT, Key::Num9),
];

/// The keys Lythos's document window keeps while it has the focus or is the window's key target: every clipboard
/// event and edit chord, and the Quick Access Toolbar's Alt+digits, which `LythosApp::keyboard` routes itself.
const DOCUMENT_KEYS: KeyUse = KeyUse::CANVAS.with_edits(EditSet::ALL).with_claims(&QUICK_ACCESS_KEYS);

pub(crate) fn document_id() -> egui::Id {
    egui::Id::unique("lythos_document")
}

/// Set `keeps_tab` only when the canvas handles Tab and Shift+Tab itself.
pub(crate) fn host_canvas(ctx: &egui::Context, keeps_tab: bool) {
    let keys = if keeps_tab { DOCUMENT_KEYS.with_keep(KeepKeys::Tab) } else { DOCUMENT_KEYS };
    focus::host_canvas(ctx, document_id(), keys);
}

pub(crate) fn focused_widget(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.memory(|m| m.focused()).filter(|id| *id != document_id())
}

pub(crate) fn widget_has_keyboard(ctx: &egui::Context) -> bool {
    focused_widget(ctx).is_some()
}

/// Whether Escape was pressed in this pass: from egui while one of Lythos's own widgets or popups has the keyboard,
/// otherwise the window's cancel, which the runtime routes to no component. Leaves it for later readers.
pub(crate) fn escape_pressed(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Escape)) || window_escape(ctx)
}

/// Whether the window's cancel (an Escape while nothing has framework focus, which the runtime takes out of egui's
/// events) is there and untaken. Key loops that read egui's events add it as an Escape press.
pub(crate) fn window_escape(ctx: &egui::Context) -> bool {
    window_cancel(ctx, false)
}

fn window_cancel(ctx: &egui::Context, take: bool) -> bool {
    let mut pending = false;
    with_window_intents(ctx, false, |intents| {
        pending = intents.untaken(&Intent::Cancel);
        take && pending && intents.take(Intent::Cancel)
    });
    pending
}
