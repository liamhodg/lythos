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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    Quit,
    Close(lythos_engine::EditContext),
}

pub struct LythosApp {
    pub session: Session,
    pub ui: UiState,
    pub services: Services,
    pub toast: Option<Toast>,
    pub dialog: Option<Dialog>,
    pub quit_confirmed: bool,
    pub(crate) framework_host: Arc<craft_host::Host>,
    pub renderer: StageRenderer,
    pub edit: EditController,
    pub(crate) interaction: crate::input::StageInteraction,
    pub docs: DocumentManager,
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
            dialog: None,
            quit_confirmed: false,
            framework_host: crate::framework::host(),
            renderer: StageRenderer::new(stage),
            edit: EditController::default(),
            interaction: Default::default(),
            docs: DocumentManager::default(),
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
        self.sync_stage();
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

    pub(crate) fn edit_history(&mut self, redo: bool) {
        self.run(if redo { "edit.redo" } else { "edit.undo" }, json!({}));
    }

    pub fn paste_text(&mut self, text: &str) {
        if lythos_engine::BlockClip::from_text(text).is_some() {
            self.run("edit.paste", json!({ "text": text }));
        } else if self.session.clipboard.is_some() {
            self.run("edit.paste", json!({}));
        }
    }

    /// Paste a picture from the system clipboard as a free picture. False if there is none.
    pub fn paste_picture(&mut self) -> bool {
        let Some(get) = self.services.clipboard_image.as_mut() else {
            return false;
        };
        let Some(png) = get() else { return false };
        self.insert_picture_bytes(png, "pasted.png".to_owned());
        true
    }

    pub fn insert_picture_file(&mut self) {
        let Some(pick) = self.services.pick_picture.as_mut() else {
            return;
        };
        if let Some(p) = pick() {
            self.insert_picture_path(&p);
        }
    }

    pub fn insert_picture_path(&mut self, p: &std::path::Path) {
        let path = p.to_string_lossy().into_owned();
        match lythos_engine::io::read_file(&path) {
            Ok(bytes) => {
                let name =
                    p.file_name().map_or_else(|| "picture".to_owned(), |n| n.to_string_lossy().into_owned());
                self.insert_picture_bytes(bytes, name);
            }
            Err(e) => self.toast = Some(Toast::error(e)),
        }
    }

    pub fn insert_picture_bytes(&mut self, bytes: Vec<u8>, name: String) {
        if crate::picture::is_large(&bytes) {
            self.docs.big_picture = Some(crate::picture::Large { bytes, name });
            return;
        }
        let b64 = lythos_engine::cmd::base64_encode(&bytes);
        self.run("insert.picture", json!({ "base64": b64, "name": name }));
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

    pub(crate) fn has_unsaved_draft(&self) -> bool {
        self.edit.has_unsaved_draft() || self.eq.has_draft() || self.ui.code.is_dirty()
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
        self.dialogs(&ctx);
        if let Some(text) = self.edit.pending_clip.take() {
            ctx.copy_text(text);
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        self.recovery_dialog(ctx);
        self.command_search(ctx);
        if let Some(big) = self.docs.big_picture.clone() {
            let mut choice = None;
            egui::Window::new("Large picture")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(format!("{} is {}.", big.name, big.describe()));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Shrink to 4000 px").clicked() {
                            choice = Some("shrink");
                        }
                        if ui.button("Insert as it is").clicked() {
                            choice = Some("asis");
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some("cancel");
                        }
                    });
                });
            match choice {
                Some("shrink") => {
                    self.docs.big_picture = None;
                    match crate::picture::downscale(&big.bytes) {
                        Some(jpg) => {
                            let stem = big.name.rsplit_once('.').map_or(big.name.as_str(), |(a, _)| a).to_owned();
                            self.run("insert.picture", json!({ "base64": lythos_engine::cmd::base64_encode(&jpg), "name": format!("{stem}.jpg") }));
                        }
                        None => {
                            self.toast = Some(Toast::error(
                                "This kind of picture cannot be shrunk here. Insert it as it is, or shrink it first.",
                            ))
                        }
                    }
                }
                Some("asis") => {
                    self.docs.big_picture = None;
                    self.run("insert.picture", json!({ "base64": lythos_engine::cmd::base64_encode(&big.bytes), "name": big.name, "as_is": true }));
                }
                Some(_) => self.docs.big_picture = None,
                None => {}
            }
        }
        if let Some(msg) = self.docs.save_error.clone() {
            let changed_on_disk = self.docs.is_conflict_for(&self.session);
            let mut then = 0;
            egui::Window::new("Could not save")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(msg);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if changed_on_disk {
                            if ui.button("Save As").clicked() {
                                then = 1;
                            }
                            if ui.button("Overwrite").clicked() {
                                then = 2;
                            }
                        }
                        if ui.button(if changed_on_disk { "Cancel" } else { "OK" }).clicked() {
                            self.docs.save_error = None;
                        }
                    });
                });
            match then {
                1 => {
                    self.docs.save_error = None;
                    self.request_save(true);
                }
                2 => {
                    self.docs.save_error = None;
                    self.confirm_overwrite();
                }
                _ => {}
            }
        }
        self.unsaved_dialog(ctx);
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
