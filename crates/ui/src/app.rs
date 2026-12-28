use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_wgpu::RenderState;
use lythos_engine::Session;
use serde_json::json;

use crate::bridge::StageCommand;
use crate::documents::DocumentManager;
use crate::editing::EditController;
use crate::renderer::{CrashAction, FrameHints, StageRenderer};
use crate::services::Services;
use crate::stage::{StageHost, StageInput, StageSize};
use crate::state::UiState;
use crate::thumbs::Thumbs;
use crate::toast::Toast;
use lythos_model::Kind;

/// The single block that the editor controls act on. It may be off stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SelectedBlock {
    pub slide: usize,
    pub block: usize,
    pub kind: Kind,
    pub free: bool,
}

impl SelectedBlock {
    pub fn box_kind(self, app: &LythosApp) -> Option<lythos_model::BoxKind> {
        if self.kind != Kind::Html {
            return None;
        }
        lythos_model::recognise_box(app.session.block(self.slide, self.block)?.html.as_deref()?)
    }
}

pub struct LythosApp {
    pub session: Session,
    pub ui: UiState,
    pub services: Services,
    pub toast: Option<Toast>,
    pub(crate) framework_host: Arc<craft_host::Host>,
    pub renderer: StageRenderer,
    pub edit: EditController,
    pub(crate) interaction: crate::input::StageInteraction,
    pub docs: DocumentManager,
    pub(crate) code: crate::code::CodeEditor,
    pub thumbs: Thumbs,
    pub palette: Option<String>,
    /// Commands that were refused or failed, newest last; the control channel and tests read it.
    pub errors: Vec<String>,
    fonts_installed: bool,
    pub eq: crate::equation::EqState,
    pub scene: crate::scene::SceneState,
    pub present: crate::present::PresentUi,
    pub(crate) export: Option<crate::export_job::ExportJob>,
    pub(crate) export_note: Option<String>,
    pub bars: crate::bars::BarState,
    pub chat: crate::chat::Chat,
}

impl LythosApp {
    pub fn new(stage: Box<dyn StageHost>, services: Services) -> Self {
        LythosApp {
            session: Session::new(),
            ui: UiState::default(),
            services,
            toast: None,
            framework_host: crate::framework::host(),
            renderer: StageRenderer::new(stage),
            edit: EditController::default(),
            interaction: Default::default(),
            docs: DocumentManager::default(),
            code: Default::default(),
            thumbs: Thumbs::default(),
            palette: None,
            errors: Vec::new(),
            fonts_installed: false,
            eq: Default::default(),
            scene: Default::default(),
            present: Default::default(),
            export: None,
            export_note: None,
            bars: Default::default(),
            chat: Default::default(),
        }
    }

    pub(crate) fn selected_block(&self) -> Option<SelectedBlock> {
        let d = self.session.active()?;
        let [lythos_engine::Target::Block { slide, block }] = d.selection.targets.as_slice() else {
            return None;
        };
        let b = d.block(*slide, *block)?;
        Some(SelectedBlock { slide: *slide, block: *block, kind: b.kind(), free: b.box_.is_some() })
    }

    /// Whether the current shot has arrived and is waiting to be started (an "On key" shot).
    pub fn shot_waiting(&self) -> bool {
        self.session.active().is_some_and(|d| d.live.ready && d.live.phase == 1 && !d.live.travelling)
    }

    pub fn idle_repaint(&self) -> Duration {
        self.renderer.idle_repaint(self.session.active(), self.ui.playing)
    }

    pub(crate) fn stage_ready(&self) -> bool {
        self.renderer.live.is_some() && self.command_enabled("nav.goto")
    }

    fn recover_from_crashes(&mut self) {
        let action = self.renderer.check_crashes(self.session.active(), Instant::now());
        if action == CrashAction::Reload && self.publish_stage() {
            self.reload_pages();
        }
    }

    pub fn restart_after_crashes(&mut self) {
        self.renderer.restart_after_crashes();
        self.reload_stage();
    }

    pub fn rename_section(&mut self, from: &str, to: &str, cards: &[usize]) {
        let to = to.trim();
        if to.is_empty() || to == from {
            return;
        }
        let html = to.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let targets: Vec<(usize, usize)> = match self.session.active().and_then(|d| d.text()) {
            Some(t) => {
                cards.iter().filter_map(|&c| Some((c, crate::cards::naming_tag(t.slides.get(c)?)?.0))).collect()
            }
            None => return,
        };
        for (slide, block) in targets {
            let op = lythos_engine::cmd::block::SetBlockText::at(slide, block, html.clone());
            self.run_typed(op);
        }
        if self.ui.collapsed.remove(from) {
            self.ui.collapsed.insert(to.to_owned());
        }
    }

    pub fn edit_card_tag(&mut self) {
        let Some(d) = self.session.active() else { return };
        let Some(card) = d.live.current().map(|s| s.card) else {
            return;
        };
        let Some(block) = d.slide(card).and_then(|sl| {
            crate::cards::naming_tag(sl)
                .map(|(i, _)| i)
                .or_else(|| sl.blocks.iter().position(|b| b.kind() == Kind::Tag))
        }) else {
            return;
        };
        self.begin_edit(card, block, None);
    }

    pub fn logic(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        self.renderer.pump();
        self.import_pump(ctx);
        self.sync_document();
        self.renderer.window_focused = ctx.input(|i| i.focused);
        self.pump_bridge(ctx);
        let manipulating = self.interaction.drag.is_some() || self.edit.is_active() || self.scene.camera;
        let hints = FrameHints {
            playing: self.ui.playing,
            manipulating,
            thumbs_open: self.thumbs.page.is_some(),
            presenting: self.presenting(),
            latex_open: self.eq.latex.is_some(),
        };
        self.renderer.prepare_frame(self.session.active(), hints, now);
        self.recover_from_crashes();
        self.forward_requests();
        self.advance_thumbs(ctx);
        self.chat_poll(ctx);
        self.equation_pump();
        self.scene_pump();
        self.present_pump(ctx);
        self.export_pump(ctx);
        self.pump_saves(ctx);
        if self.session.pump_recovery(now) {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        self.bars_pump(ctx);
        self.open_dropped(ctx);
        self.tick_edit(now);
    }

    pub fn paste_text(&mut self, text: &str) {
        if lythos_engine::BlockClip::from_text(text).is_some() {
            self.run("edit.paste", json!({ "text": text }));
        } else if self.session.clipboard.is_some() {
            self.run("edit.paste", json!({}));
        }
    }

    pub fn drag_stage(&mut self, from: (f64, f64), to: (f64, f64)) {
        let Some(d) = self.session.active() else { return };
        let size = stage_size(d);
        let dims = size.dimensions();
        if !self.begin_drag(from, 8.0) {
            return;
        }
        for i in 1..=6 {
            let f = f64::from(i) / 6.0;
            self.update_drag((from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f), dims, false, false);
        }
        self.finish_drag(dims);
    }

    pub fn send_stage_input(&mut self, e: StageInput) {
        self.renderer.input(e);
    }

    pub fn send_stage_message(&mut self, msg: &StageCommand<'_>) {
        self.renderer.send(msg);
    }

    pub fn toggle_list(&mut self, ordered: bool) {
        if self.edit.is_active() {
            self.edit_exec(if ordered { "numbering" } else { "bullets" });
            return;
        }
        let Some(t) = self.selected_block().filter(|t| t.kind == Kind::Text) else {
            return;
        };
        let Some(text) = self.session.block(t.slide, t.block).and_then(|b| b.text.as_deref()) else {
            return;
        };
        let html = lythos_model::html::toggle_list(text, ordered);
        let op = lythos_engine::cmd::block::SetBlockText::at(t.slide, t.block, html);
        self.run_typed(op);
    }

    pub fn edit_exec(&mut self, cmd: &str) {
        if self.renderer.live.is_none() || !self.edit.is_active() || !self.commit_burst() {
            return;
        }
        self.renderer.send(&StageCommand::Exec { cmd, value: None });
    }

    /// Colour the selection of the block being edited; "" gives it back its own colour.
    pub fn edit_colour(&mut self, value: &str) {
        if self.renderer.live.is_none() || !self.edit.is_active() || !self.commit_burst() {
            return;
        }
        self.renderer.send(&StageCommand::Exec { cmd: "colour", value: Some(value) });
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, rs: Option<&RenderState>) {
        let ctx = ui.ctx().clone();
        if !self.fonts_installed {
            crate::theme::install_fonts(&ctx);
            ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
            self.fonts_installed = true;
        }
        if self.ui.theme_mode == 2 {
            self.ui.brightness = match ctx.input(|i| i.raw.system_theme) {
                Some(egui::Theme::Dark) => crate::theme::Brightness::Dark,
                _ => crate::theme::Brightness::Light,
            };
        }
        let tokens = crate::theme::Tokens::for_brightness(self.ui.brightness);
        crate::theme::apply(&ctx, &tokens);
        self.present_keys(&ctx);
        self.global_shortcuts(&ctx);
        if let Some(rs) = rs {
            self.renderer.upload_frame(rs);
            self.snap_hold(rs);
        }
        // The immediate viewport draws now. Bind this tick's selected texture
        // first, since the previous one may already contain a later paint.
        self.audience_window(&ctx);
        crate::chrome::draw(self, ui);
        crate::toast::show(&mut self.toast, &ctx);
        self.recovery_dialog(&ctx);
        self.command_search(&ctx);
        self.picture_dialog(&ctx);
        self.save_error_dialog(&ctx);
        self.unsaved_dialog(&ctx);
        if let Some(text) = self.edit.pending_clip.take() {
            ctx.copy_text(text);
        }
    }

    pub fn edits_locked(&self) -> bool {
        self.present.show.as_ref().is_some_and(|s| s.fullscreen)
    }
}

pub(crate) fn height_over_width(d: Option<&lythos_engine::DocState>) -> f32 {
    let s = d.map_or_else(StageSize::default, stage_size);
    s.h as f32 / s.w as f32
}

pub fn stage_size(d: &lythos_engine::DocState) -> StageSize {
    let size = d.stage_dimensions();
    StageSize { w: size.w as u32, h: size.h as u32, ..StageSize::default() }
}
