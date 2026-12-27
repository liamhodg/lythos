//! Presenting. On one display the stage goes fullscreen and plays the deck as a
//! browser would; nothing can be edited while presenting, and
//! Esc leaves. With two displays the presenter view opens an audience window that shows the Live
//! page's frame and nothing the editor draws over it, while the editor window stays complete; a
//! hold freezes the audience while something is being changed.

use std::process::Child;
#[cfg(target_os = "macos")]
use std::process::Command;
use std::time::{Duration, Instant};

use egui::{Color32, RichText, pos2, vec2};
use serde_json::json;

use crate::app::LythosApp;
use crate::stage::StageSize;
use crate::texture::StageTexture;
use crate::theme::{self, Tokens};

/// Slide Show > Options and Displays.
#[derive(Clone, Debug)]
pub struct Options {
    pub deck_controls: bool,
    pub progress_bar: bool,
    pub click_advances: bool,
    pub hold_while_typing: bool,
    pub presenter_view: bool,
    /// 0 is the editor's own display; 1 is the display to its right.
    pub audience_display: u8,
}

impl Default for Options {
    fn default() -> Self {
        Options { deck_controls: true, progress_bar: true, click_advances: true, hold_while_typing: true, presenter_view: false, audience_display: 1 }
    }
}

/// A show under way in this window.
#[derive(Debug)]
pub struct Show {
    pub started: Instant,
    pub last_move: Instant,
    /// The window went fullscreen (one display), as against presenting through an audience window.
    pub fullscreen: bool,
    pub top_until: Option<Instant>,
}

/// Everything presenting keeps between frames.
#[derive(Default)]
pub struct PresentUi {
    pub opts: Options,
    pub show: Option<Show>,
    /// The page's viewport while it is not the stage's own size.
    /// A fullscreen request from the page, for the next frame to act on.
    pub want_fullscreen: Option<bool>,
    pub hold: bool,
    pub hold_auto: Option<Instant>,
    pub released: Option<Instant>,
    snap_pending: bool,
    pub hold_tex: Option<StageTexture>,
    pub audience_open: bool,
    audience_size: Option<(u32, u32)>,
    sleep_guard: Option<Child>,
    applied_opts: Option<(bool, bool, bool, bool)>,
}

/// Where a show starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Beginning,
    CurrentShot,
}

impl LythosApp {
    /// The stage's current frame as a texture, with nothing drawn over it.
    pub fn tex_ref(&self) -> Option<egui::TextureId> {
        self.tex.as_ref().map(|t| t.id)
    }

    /// The stage has painted at least once.
    pub fn has_stage_frame(&self) -> bool {
        self.tex.is_some()
    }

    /// Report the actual transport only after the first paint.
    pub fn stage_frame_transport(&self) -> Option<&'static str> {
        let (_, page) = self.live?;
        self.stage.frame_info(page)?;
        Some(if self.stage.gpu_frame(page).is_some() { "gpu" } else { "cpu" })
    }

    /// Self-measurement: the live page's paint counter and its size in pixels.
    pub fn stage_generation(&self) -> Option<(u64, u32, u32)> {
        let (_, page) = self.live?;
        self.stage.frame_info(page)
    }

    pub fn presenting(&self) -> bool {
        self.present.show.is_some()
    }

    /// The size the page is laid out at now.
    pub fn live_size_now(&self, d: &lythos_engine::DocState) -> StageSize {
        crate::app::stage_size(d)
    }

    /// F5 and Shift+F5, Slide Show > Start, the title bar's Present pill.
    pub fn start_show(&mut self, from: From) {
        if self.live.is_none() || self.session.active().is_none() {
            return;
        }
        // A hidden slide is never shown: the show starts at the first one that is not hidden.
        let start = self.session.active().map(|d| crate::export_job::nearest_visible(d, if from == From::Beginning { 0 } else { d.live.cur }));
        if let Some(shot) = start.filter(|s| from == From::Beginning || self.session.active().is_some_and(|d| *s != d.live.cur)) {
            self.run("nav.goto", json!({ "shot": shot, "travel": false }));
        }
        // A show plays: lift a pause left on the timeline.
        if !self.ui.playing {
            self.ui.playing = true;
            self.set_playing(true);
        }
        if self.present.show.is_none() {
            self.present.show = Some(Show { started: Instant::now(), last_move: Instant::now(), fullscreen: false, top_until: None });
        }
        if self.present.opts.presenter_view {
            self.present.audience_open = true;
        } else {
            self.present.want_fullscreen = Some(true);
        }
        self.run("select.clear", json!({}));
    }

    pub fn end_show(&mut self) {
        if self.present.show.is_none() {
            return;
        }
        self.present.want_fullscreen = Some(false);
        self.present.audience_open = false;
        self.present.audience_size = None;
        self.present.show = None;
        self.set_hold(false);
    }

    /// Per-frame presenting work, called from `logic`.
    pub fn present_pump(&mut self, ctx: &egui::Context) {
        if let Some(on) = self.present.want_fullscreen.take() {
            self.apply_fullscreen(ctx, on);
        }
        self.sync_deck_ui();
        // The page is laid out once, at the stage's own size and one pixel density, whatever the
        // window, a pane or a show does around it: only the picture is scaled to fit. Laying it
        // out again at another size would wrap text differently.
        if self.present.hold_auto.is_some_and(|t| t.elapsed() > Duration::from_secs(5)) {
            self.set_hold(false);
        }
        self.pointer_hide(ctx);
    }

    fn apply_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        if on {
            if self.present.show.is_none() {
                self.present.show = Some(Show { started: Instant::now(), last_move: Instant::now(), fullscreen: true, top_until: None });
            }
            if let Some(s) = self.present.show.as_mut() {
                s.fullscreen = true;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            self.keep_awake(true);
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            self.keep_awake(false);
            self.present.show = None;
        }
        if let Some((_, page)) = self.live {
            self.stage.send(page, &json!({ "op": "fs.state", "on": on }));
        }
    }

    /// Display sleep is inhibited while the stage is fullscreen.
    fn keep_awake(&mut self, on: bool) {
        if let Some(mut c) = self.present.sleep_guard.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        #[cfg(target_os = "macos")]
        if on {
            self.present.sleep_guard = Command::new("caffeinate").args(["-d", "-i", "-w", &std::process::id().to_string()]).spawn().ok();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = on;
    }

    /// Show or hide the deck's own controls and progress bar, and whether a click advances.
    fn sync_deck_ui(&mut self) {
        let o = &self.present.opts;
        let show = self.present.show.is_some();
        let now = (o.deck_controls, o.progress_bar, o.click_advances && show, show);
        if self.present.applied_opts == Some(now) {
            return;
        }
        if let Some((_, page)) = self.live {
            self.stage.send(page, &json!({ "op": "deck.ui", "controls": now.0, "progress": now.1, "click": now.2, "show": now.3 }));
            self.present.applied_opts = Some(now);
        }
    }

    fn pointer_hide(&mut self, ctx: &egui::Context) {
        let moved = ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO || i.pointer.any_pressed());
        let idle = self.editing.is_none() && self.drag.is_none();
        if let Some(s) = self.present.show.as_mut() {
            if moved {
                s.last_move = Instant::now();
            }
            if s.fullscreen && idle && s.last_move.elapsed() > Duration::from_secs(2) {
                ctx.set_cursor_icon(egui::CursorIcon::None);
            }
        }
    }

    /// Escape leaves the show unless it is closing something else first.
    pub fn present_keys(&mut self, ctx: &egui::Context) {
        if self.presenting()
            && self.editing.is_none()
            && self.eq.latex.is_none()
            && self.eq.popover.is_none()
            && !self.scene.camera
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            let selected = self.session.active().is_some_and(|d| !d.selection.targets.is_empty());
            if selected {
                self.run("select.clear", json!({}));
            } else {
                self.end_show();
            }
        }
        let (f5, shift, h) = ctx.input(|i| (i.key_pressed(egui::Key::F5), i.modifiers.shift, i.key_pressed(egui::Key::H)));
        if f5 {
            self.start_show(if shift { From::CurrentShot } else { From::Beginning });
        }
        if h && self.presenting() && self.editing.is_none() && !crate::framework::widget_has_keyboard(ctx) {
            self.set_hold(!self.present.hold);
        }
    }

    // ------------------------------------------------------------ hold

    /// Freeze the audience window on its last frame, or let it rejoin the live one.
    pub fn set_hold(&mut self, on: bool) {
        if on == self.present.hold {
            return;
        }
        self.present.hold = on;
        self.present.hold_auto = None;
        if on {
            self.present.snap_pending = true;
        } else {
            self.present.released = Some(Instant::now());
        }
    }

    /// A hold the app puts on by itself (Text edit, shots changing) and takes off again.
    pub fn auto_hold(&mut self) {
        if self.present.audience_open && !self.present.hold {
            self.set_hold(true);
            self.present.hold_auto = Some(Instant::now());
        }
    }

    pub fn auto_release(&mut self) {
        if self.present.hold_auto.is_some() {
            self.set_hold(false);
        }
    }

    /// Copy the live frame into the held texture when a hold has just begun.
    pub(crate) fn snap_hold(&mut self, rs: &egui_wgpu::RenderState) {
        if !std::mem::take(&mut self.present.snap_pending) {
            return;
        }
        let Some((_, page)) = self.live else { return };
        let slot = &mut self.present.hold_tex;
        self.stage.with_frame(page, &mut |f| {
            StageTexture::ensure(slot, rs, f.w, f.h);
            if let Some(t) = slot.as_mut() {
                t.write(rs, f.bgra, [0, 0, f.w, f.h]);
            }
        });
    }

    // ------------------------------------------------------------ the audience window

    /// The audience window: the Live page's frame, fitted, and nothing else.
    pub fn audience_window(&mut self, ctx: &egui::Context) {
        if !self.present.audience_open {
            return;
        }
        let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
        let offset = f32::from(self.present.opts.audience_display) * monitor.x;
        let builder = egui::ViewportBuilder::default()
            .with_title("Lythos — audience")
            .with_decorations(false)
            .with_position(pos2(offset, 0.0))
            .with_inner_size(monitor)
            .with_fullscreen(true);
        let live = self.tex.as_ref().map(|t| (t.id, t.w, t.h));
        let held = self.present.hold_tex.as_ref().map(|t| t.id);
        let hold = self.present.hold;
        let fade = self.present.released.map(|t| (t.elapsed().as_secs_f32() / 0.2).clamp(0.0, 1.0));
        let mut size_seen = None;
        let mut closed = false;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("lythos-audience"), builder, |ctx, _| {
            closed = ctx.input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape));
            let r = ctx.content_rect();
            size_seen = Some((r.width().round() as u32, r.height().round() as u32));
            egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(ctx, |ui| {
                let area = ui.max_rect();
                let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                let fit = |w: u32, h: u32| {
                    let k = (area.width() / w.max(1) as f32).min(area.height() / h.max(1) as f32);
                    egui::Rect::from_center_size(area.center(), vec2(w as f32 * k, h as f32 * k))
                };
                if let Some((id, w, h)) = live {
                    let rect = fit(w, h);
                    if hold {
                        if let Some(hid) = held {
                            ui.painter().image(hid, rect, uv, Color32::WHITE);
                        }
                    } else {
                        if let (Some(f), Some(hid)) = (fade.filter(|f| *f < 1.0), held) {
                            ui.painter().image(hid, rect, uv, Color32::WHITE);
                            ui.painter().image(id, rect, uv, Color32::from_white_alpha((f * 255.0) as u8));
                        } else {
                            ui.painter().image(id, rect, uv, Color32::WHITE);
                        }
                    }
                }
            });
        });
        self.present.audience_size = size_seen.filter(|_| self.present.show.is_some());
        if closed {
            self.end_show();
        }
        if fade.is_some_and(|f| f < 1.0) {
            ctx.request_repaint();
        }
    }
}

// ---------------------------------------------------------------- drawing

/// The editor window while presenting on one display: the stage and what floats over it.
pub fn draw(app: &mut LythosApp, ui: &mut egui::Ui, t: &Tokens) {
    crate::chrome::stage_area_in(app, ui, t, 0.0);
    let ctx = ui.ctx().clone();
    top_bar(app, &ctx, t);
    if app.present.hold {
        chip(&ctx, "Held", t);
    }
}

fn chip(ctx: &egui::Context, text: &str, t: &Tokens) {
    egui::Area::new(egui::Id::unique("lythos-chip")).order(egui::Order::Foreground).anchor(egui::Align2::LEFT_BOTTOM, vec2(14.0, -14.0)).show(
        ctx,
        |ui| {
            egui::Frame::new().fill(t.accent).corner_radius(4).inner_margin(egui::Margin::symmetric(8, 3)).show(ui, |ui| {
                ui.label(RichText::new(text).font(theme::bold(12.0)).color(t.accent_text));
            });
        },
    );
}

/// Moving the pointer to the top edge shows a slim bar; it hides 800 ms after the pointer leaves.
fn top_bar(app: &mut LythosApp, ctx: &egui::Context, t: &Tokens) {
    let y = ctx.input(|i| i.pointer.hover_pos().map(|p| p.y));
    let Some(show) = app.present.show.as_mut() else { return };
    if y.is_some_and(|y| y < 6.0 || (y < 44.0 && show.top_until.is_some())) {
        show.top_until = Some(Instant::now() + Duration::from_millis(800));
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        show.top_until = None;
    }
    if !show.top_until.is_some_and(|u| Instant::now() < u) {
        return;
    }
    ctx.request_repaint_after(Duration::from_millis(100));
    let (mut leave, mut hold) = (false, false);
    let elapsed = show.started.elapsed().as_secs();
    egui::Area::new(egui::Id::unique("lythos-topbar")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_TOP, vec2(0.0, 0.0)).show(
        ctx,
        |ui| {
            egui::Frame::new()
                .fill(t.chrome)
                .corner_radius(egui::CornerRadius { nw: 0, ne: 0, sw: 10, se: 10 })
                .inner_margin(egui::Margin::symmetric(14, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Live {:02}:{:02}", elapsed / 60, elapsed % 60))
                                .font(theme::bold(12.0))
                                .color(Color32::from_rgb(0xD6, 0x39, 0x31)),
                        );
                        hold = ui.button("Hold frame (H)").clicked();
                        leave = ui.button("Leave (Esc)").clicked();
                    });
                });
        },
    );
    if hold {
        app.set_hold(!app.present.hold);
    }
    if leave {
        app.end_show();
    }
}

// ---------------------------------------------------------------- Slide Show tab

pub fn ribbon(app: &mut LythosApp, ui: &mut egui::Ui) {
    use lythos_chrome::icons::Icon;
    use lythos_chrome::widgets::{big_button, big_button_ex, check_item, dropdown, group, rows, small_button};
    let ready = app.live.is_some() && app.session.active().is_some_and(|d| !d.live.shots.is_empty());
    group(ui, |ui| {
        if big_button(ui, Icon::PlayFromStart, "From Beginning", ready).on_hover_text("F5").clicked() {
            app.start_show(From::Beginning);
        }
        if big_button(ui, Icon::PlayFromCurrent, "From Current Shot", ready).on_hover_text("Shift+F5").clicked() {
            app.start_show(From::CurrentShot);
        }
        if big_button(ui, Icon::Expand, "Fullscreen Stage", ready).clicked() {
            app.present.opts.presenter_view = false;
            app.start_show(From::CurrentShot);
        }
    });
    group(ui, |ui| {
        let on = app.present.opts.presenter_view;
        if big_button_ex(ui, Icon::PresenterView, "Presenter View", true, false, on)
            .0
            .on_hover_text("With a second display, present there and keep editing here")
            .clicked()
        {
            app.present.opts.presenter_view = !on;
        }
        rows(ui, |ui| {
            let label = if app.present.opts.audience_display == 0 { "Audience: this display" } else { "Audience: display to the right" };
            dropdown(ui, "Audience display", label, 190.0, true, |ui| {
                if ui.selectable_label(app.present.opts.audience_display == 0, "This display").clicked() {
                    app.present.opts.audience_display = 0;
                    ui.close();
                }
                if ui.selectable_label(app.present.opts.audience_display == 1, "The display to the right").clicked() {
                    app.present.opts.audience_display = 1;
                    ui.close();
                }
            });
            let held = app.present.hold;
            if small_button(ui, Icon::Pause, "Hold audience frame", true, held).on_hover_text("H while presenting").clicked() {
                app.set_hold(!held);
            }
        });
    });
    group(ui, |ui| {
        rows(ui, |ui| {
            let o = app.present.opts.clone();
            if check_item(ui, "Show deck controls", true, o.deck_controls).clicked() {
                app.present.opts.deck_controls = !o.deck_controls;
            }
            if check_item(ui, "Show progress bar", true, o.progress_bar).clicked() {
                app.present.opts.progress_bar = !o.progress_bar;
            }
            if check_item(ui, "Click advances", true, o.click_advances).clicked() {
                app.present.opts.click_advances = !o.click_advances;
            }
        });
        rows(ui, |ui| {
            let o = app.present.opts.clone();
            if check_item(ui, "Hold while typing", true, o.hold_while_typing).clicked() {
                app.present.opts.hold_while_typing = !o.hold_while_typing;
            }
        });
        let notes = app.ui.strip == crate::state::Strip::Notes;
        if big_button_ex(ui, Icon::Notes, "Notes", true, false, notes).0.clicked() {
            app.ui.strip = if notes { crate::state::Strip::Timeline } else { crate::state::Strip::Notes };
            app.ui.show_strip = true;
        }
    });
}

/// The bottom strip's Notes view: the notes of the card on show, committed when the field loses focus.
pub fn notes(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(card) = app.session.active().and_then(|d| d.live.shots.get(d.live.cur).map(|s| s.card)) else {
        ui.label(RichText::new("Notes appear once the stage has started.").font(theme::font(12.0)).color(tk.text_dim));
        return;
    };
    let cur = app.session.active().and_then(|d| d.slide(card)).and_then(|s| s.notes.clone()).unwrap_or_default();
    let id = egui::Id::unique("notes-edit").with(card);
    let mut v = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| cur.clone());
    let lid = ui.label(RichText::new(format!("Notes for card {}", card + 1)).font(theme::font(12.0)).color(tk.text_dim)).id;
    let r = ui
        .add(egui::TextEdit::multiline(&mut v).desired_width(f32::INFINITY).desired_rows(2).hint_text("Speaker notes: never shown on the stage"))
        .labelled_by(lid);
    ui.data_mut(|d| d.insert_temp(id, v.clone()));
    if r.lost_focus() && v != cur {
        ui.data_mut(|d| d.remove_temp::<String>(id));
        app.run("card.notes", json!({ "slide": card, "text": v }));
    } else if !r.has_focus() {
        ui.data_mut(|d| d.remove_temp::<String>(id));
    }
}
