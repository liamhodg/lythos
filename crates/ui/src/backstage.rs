use egui::{Color32, CornerRadius, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use lythos_chrome::theme::{self, Tokens};
use serde_json::json;

use crate::app::LythosApp;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Info,
    New,
    Import,
    Recent,
    Export,
    Settings,
    About,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportOpts {
    pub kind: usize,
    pub range: usize,
    pub moment: usize,
    pub page_size: usize,
    pub resolution: usize,
    pub quality: usize,
    pub text_layer: bool,
    pub bookmarks: bool,
    pub deck_controls: bool,
    pub page_numbers: bool,
}

impl Default for ExportOpts {
    fn default() -> Self {
        ExportOpts {
            kind: 0,
            range: 0,
            moment: 0,
            page_size: 0,
            resolution: 1,
            quality: 1,
            text_layer: true,
            bookmarks: true,
            deck_controls: false,
            page_numbers: false,
        }
    }
}

pub const EXPORT_KINDS: [&str; 5] = ["PDF", "Images", "Standalone HTML", "Folder", "Zip"];
const RESOLUTIONS: [(u32, u32); 3] = [(1920, 1080), (2880, 1620), (3840, 2160)];

pub fn resolution(i: usize) -> (u32, u32) {
    RESOLUTIONS[i.min(2)]
}

pub fn show(app: &mut LythosApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    if crate::framework::escape_pressed(ui.ctx()) {
        app.ui.backstage = false;
    }
    egui::Panel::left("lythos-backstage-rail")
        .exact_size(210.0)
        .frame(egui::Frame::new().fill(t.chrome).inner_margin(egui::Margin::symmetric(10, 14)))
        .show(ui, |ui| rail(app, ui, &t));
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(t.canvas).inner_margin(egui::Margin::symmetric(26, 22)))
        .show(ui, |ui| {
            if app.session.active().is_none() && matches!(app.ui.backstage_page, Page::Info | Page::Export) {
                ui.label(
                    RichText::new("No deck is open. Choose Open on the left.")
                        .font(theme::font(13.0))
                        .color(t.text_dim),
                );
                return;
            }
            crate::shell::pane_visuals(ui, &t);
            match app.ui.backstage_page {
                Page::Info => info_page(app, ui, &t),
                Page::New => new_page(app, ui, &t),
                Page::Import => import_page(app, ui, &t),
                Page::Recent => recent_page(app, ui, &t),
                Page::Export => export_page(app, ui, &t),
                Page::Settings => settings_page(app, ui, &t),
                Page::About => about_page(ui, &t),
            }
        });
}

fn rail_item(ui: &mut Ui, t: &Tokens, label: &str, selected: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    if selected {
        ui.painter().rect_filled(r, CornerRadius::same(4), t.card);
        ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(3.0, r.height())), 0.0, t.accent);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(4), t.hover);
    }
    ui.painter().text(
        pos2(r.min.x + 12.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        if selected { theme::bold(13.0) } else { theme::font(13.0) },
        t.text,
    );
    resp.clicked()
}

fn rail(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    let back = ui.add(
        egui::Button::new(RichText::new("←  Back to deck").font(theme::font(13.0)).color(t.text)).frame(false),
    );
    if back.clicked() {
        app.ui.backstage = false;
    }
    ui.add_space(14.0);
    let page = app.ui.backstage_page;
    if rail_item(ui, t, "Info", page == Page::Info) {
        app.ui.backstage_page = Page::Info;
    }
    if rail_item(ui, t, "New", page == Page::New) {
        app.ui.backstage_page = Page::New;
    }
    if rail_item(ui, t, "Open", false) {
        app.run_command("file.open");
        app.ui.backstage = false;
    }
    if rail_item(ui, t, "Save", false) {
        app.run_command("file.save");
    }
    if rail_item(ui, t, "Save As", false) {
        app.run_command("file.save_as");
    }
    if rail_item(ui, t, "Import", page == Page::Import) {
        app.ui.backstage_page = Page::Import;
    }
    if rail_item(ui, t, "Export", page == Page::Export) {
        app.ui.backstage_page = Page::Export;
    }
    if rail_item(ui, t, "Recent", page == Page::Recent) {
        app.ui.backstage_page = Page::Recent;
    }
    if rail_item(ui, t, "Settings", page == Page::Settings) {
        app.ui.backstage_page = Page::Settings;
    }
    if rail_item(ui, t, "About", page == Page::About) {
        app.ui.backstage_page = Page::About;
    }
}

fn stat_card(ui: &mut Ui, t: &Tokens, w: f32, head: &str, value: &str, note: &str) {
    egui::Frame::new()
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.card_border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(w - 22.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(head).font(theme::font(10.5)).color(t.text_dim));
                ui.label(RichText::new(value).font(theme::bold(15.0)).color(t.text));
                ui.label(RichText::new(note).font(theme::font(10.5)).color(t.text_dim));
            });
        });
}

pub(crate) fn human_size(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.2} MB", n as f64 / 1_048_576.0)
    }
}

fn info_page(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    use lythos_engine::cmd::inspect::{role, state_name};
    let d = match app.session.synced_doc() {
        Ok(doc) => doc,
        Err(err) => {
            ui.colored_label(t.text, err.to_string());
            return;
        }
    };
    let archive = d.archive();
    ui.label(RichText::new(format!("{}.lys", d.title())).font(theme::bold(22.0)).color(t.text));
    let place = d.path.as_deref().unwrap_or("not saved yet");
    let kind = if d.imported { "imported deck" } else { "Lythos deck · tar, uncompressed" };
    ui.label(RichText::new(format!("{place}  ·  {kind}")).font(theme::font(11.0)).color(t.text_dim));
    ui.add_space(10.0);
    let w = ((ui.available_width() - 3.0 * 8.0) / 4.0).max(120.0);
    ui.horizontal(|ui| {
        let mb = archive.total_bytes() as f64 / 1_048_576.0;
        stat_card(
            ui,
            t,
            w,
            "Held in memory",
            &format!("{} files · {mb:.1} MB", archive.len()),
            "Nothing is unpacked to disk",
        );
        let (edit, note) = match d.level {
            lythos_model::Level::PlayOnly => ("Play only", "No card text or engine hooks found"),
            lythos_model::Level::Text => ("Text only", "Loader found, no engine hooks"),
            _ => ("Text and scene", "Loader and engine hooks found"),
        };
        stat_card(ui, t, w, "Editing", edit, note);
        let shots = d.live.shots.len();
        let slides = d.text().map_or_else(
            || "no card text".into(),
            |text| {
                let n = text.slides.len();
                if shots > 0 { format!("{shots} shots · {n} slides") } else { format!("{n} slides") }
            },
        );
        let size = crate::app::stage_size(d);
        stat_card(ui, t, w, "Contents", &slides, &format!("Stage {} × {}", size.w, size.h));
        stat_card(ui, t, w, "Network", "Blocked", "This deck cannot reach the internet");
    });
    if let Some(e) = d.text_error() {
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!("text.json could not be read: {e}"))
                .color(Color32::from_rgb(0xB3, 0x30, 0x1A))
                .font(theme::font(12.0)),
        );
    }
    ui.add_space(12.0);
    let mut action: Option<(String, &'static str)> = None;
    egui::Frame::new()
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.card_border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            let inner = ui.available_width();
            ui.set_width(inner);
            egui::ScrollArea::vertical()
                .max_height((ui.ctx().content_rect().height() - 330.0).max(160.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_max_width(inner);
                    egui::Grid::new("members")
                        .num_columns(5)
                        .spacing([20.0, 9.0])
                        .min_col_width(60.0)
                        .striped(false)
                        .show(ui, |ui| {
                            for h in ["Member", "What it is", "Size", "State", ""] {
                                ui.label(RichText::new(h).font(theme::bold(11.5)).color(t.text));
                            }
                            ui.end_row();
                            for (p, entry) in archive.iter() {
                                ui.label(RichText::new(p).monospace().size(11.5));
                                ui.label(RichText::new(role(p)).font(theme::font(11.5)).color(t.text_dim));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(human_size(entry.bytes.len() as u64))
                                            .font(theme::font(11.5))
                                            .color(t.text),
                                    );
                                });
                                let colour = match entry.origin {
                                    lythos_archive::Origin::Added => Color32::from_rgb(0x2E, 0x6F, 0xD8),
                                    lythos_archive::Origin::Modified => Color32::from_rgb(0x9C, 0x4A, 0x07),
                                    lythos_archive::Origin::Original => t.text_dim,
                                };
                                ui.label(
                                    RichText::new(state_name(entry.origin)).font(theme::font(11.5)).color(colour),
                                );
                                ui.horizontal(|ui| {
                                    for (label, what) in [("Replace", "replace"), ("Extract", "extract")] {
                                        if ui
                                            .add(
                                                egui::Button::new(RichText::new(label).font(theme::font(11.5)))
                                                    .frame(false),
                                            )
                                            .clicked()
                                        {
                                            action = Some((p.to_owned(), what));
                                        }
                                    }
                                });
                                ui.end_row();
                            }
                        });
                });
        });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Export folder").clicked() {
                app.export_folder();
            }
            if ui.button("Add file").clicked() {
                app.add_file_with_picker();
            }
        });
    });
    problems_section(app, ui, t);
    if let Some((member, what)) = action {
        member_action(app, &member, what);
    }
}

fn problems_section(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    let Some(d) = app.session.active() else { return };
    let skipped: Vec<(String, String)> =
        d.report.skipped.iter().map(|k| (k.path.clone(), format!("{:?}", k.reason))).collect();
    let (shots, labels) = lythos_engine::cmd::scene::problems(d);
    if skipped.is_empty() && shots.is_empty() && labels.is_empty() && app.renderer.dropped_messages == 0 {
        return;
    }
    ui.add_space(10.0);
    ui.label(RichText::new("Problems").font(theme::bold(13.0)).color(t.text));
    for (p, why) in &skipped {
        ui.label(
            RichText::new(format!("{p}  ·  skipped: {why}. Not written on save."))
                .font(theme::font(11.5))
                .color(t.text_dim)
                .strikethrough(),
        );
    }
    if app.renderer.dropped_messages > 0 {
        ui.label(
            RichText::new(format!(
                "The page sent {} message{} that Lythos ignored (unknown, malformed or too large).",
                app.renderer.dropped_messages,
                if app.renderer.dropped_messages == 1 { "" } else { "s" }
            ))
            .font(theme::font(11.5))
            .color(t.text_dim),
        );
    }
    if !shots.is_empty() || !labels.is_empty() {
        ui.horizontal(|ui| {
            let names: Vec<String> = shots.iter().chain(labels.iter()).cloned().collect();
            ui.label(
                RichText::new(format!(
                    "The scene settings refer to {} this deck does not have: {}",
                    if names.len() == 1 { "a shot or label" } else { "shots or labels" },
                    names.join(", ")
                ))
                .font(theme::font(11.5))
                .color(t.text_dim),
            );
            if ui.button("Remove").clicked()
                && let Ok(prune) = lythos_engine::cmd::scene::StagePrune::new(shots, labels)
            {
                app.run_typed(prune);
            }
        });
    }
}

fn member_action(app: &mut LythosApp, member: &str, what: &str) {
    if what == "replace" {
        let Some(pick) = app.services.pick_open.as_mut() else {
            return;
        };
        if let Some(p) = pick() {
            app.run("archive.replace", json!({ "member": member, "from": p }));
        }
    } else {
        crate::chrome::extract_member(app, member);
    }
}

fn option_row(ui: &mut Ui, t: &Tokens, label: &str, names: &[&str], selected: usize) -> Option<usize> {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.label(RichText::new(label).font(theme::font(12.0)).color(t.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Right to left, so the segments are drawn last first.
            if let Some(i) = lythos_chrome::widgets::segmented(ui, names, selected, true) {
                out = Some(i);
            }
        });
    });
    out
}

fn toggle_row(ui: &mut Ui, t: &Tokens, label: &str, on: bool) -> Option<bool> {
    option_row(ui, t, label, &["On", "Off"], usize::from(!on)).map(|i| i == 0)
}

fn export_page(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(170.0);
            ui.label(RichText::new("Export").font(theme::bold(18.0)).color(t.text));
            ui.add_space(6.0);
            for (i, name) in EXPORT_KINDS.iter().enumerate() {
                if rail_item(ui, t, name, app.ui.export.kind == i) {
                    app.ui.export.kind = i;
                }
            }
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.set_width(380.0);
            export_options(app, ui, t);
        });
        ui.add_space(18.0);
        ui.vertical(|ui| {
            export_preview(app, ui, t);
        });
    });
}

fn export_options(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    let kind = app.ui.export.kind;
    let shots = app.session.active().map_or(0, |d| d.live.shots.len());
    ui.label(RichText::new(EXPORT_KINDS[kind]).font(theme::bold(16.0)).color(t.text));
    let blurb = match kind {
        0 => "One page per shot.",
        1 => "One image per shot.",
        2 => "One file that plays anywhere.",
        3 => "All the deck's files in a folder.",
        _ => "All the deck's files in a zip.",
    };
    ui.label(RichText::new(blurb).font(theme::font(11.5)).color(t.text_dim));
    ui.add_space(8.0);
    if kind <= 1 {
        let mut o = app.ui.export.clone();
        egui::Frame::new()
            .fill(t.card)
            .stroke(Stroke::new(1.0, t.card_border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(12, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(i) = option_row(ui, t, "Range", &["All shots", "Per slide", "Current"], o.range) {
                    o.range = i;
                }
                if let Some(i) = option_row(ui, t, "Moment", &["Poster time", "End"], o.moment) {
                    o.moment = i;
                }
                if kind == 0
                    && let Some(i) = option_row(ui, t, "Page size", &["Stage shape", "A4", "Letter"], o.page_size)
                {
                    o.page_size = i;
                }
                if let Some(i) = option_row(ui, t, "Resolution", &["1920", "2880 × 1620", "3840"], o.resolution) {
                    o.resolution = i;
                }
                if kind == 0 {
                    if let Some(i) =
                        option_row(ui, t, "Image quality", &["JPEG 80", "JPEG 90", "95", "Lossless"], o.quality)
                    {
                        o.quality = i;
                    }
                    if let Some(v) = toggle_row(ui, t, "Selectable text layer", o.text_layer) {
                        o.text_layer = v;
                    }
                    if let Some(v) = toggle_row(ui, t, "Bookmarks from titles", o.bookmarks) {
                        o.bookmarks = v;
                    }
                }
                if let Some(v) = toggle_row(ui, t, "Deck controls and progress bar", o.deck_controls) {
                    o.deck_controls = v;
                }
                if kind == 0
                    && let Some(v) = toggle_row(ui, t, "Page numbers", o.page_numbers)
                {
                    o.page_numbers = v;
                }
            });
        app.ui.export = o;
        ui.add_space(8.0);
        let (w, h) = resolution(app.ui.export.resolution);
        let mb = (shots as f64) * f64::from(w) * f64::from(h) * 0.12 / 1_048_576.0
            * [0.8, 1.0, 1.4, 4.0][app.ui.export.quality.min(3)];
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{shots} {} · about {mb:.0} MB",
                        if kind == 0 { "pages" } else { "images" }
                    ))
                    .font(theme::bold(12.0))
                    .color(t.text),
                );
                ui.label(
                    RichText::new(format!("{w} × {h} px · roughly {} seconds", (shots as f64 * 0.65).round()))
                        .font(theme::font(11.0))
                        .color(t.text_dim),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let busy = app.export_busy();
                if busy && ui.button("Cancel").clicked() {
                    app.cancel_export();
                }
                let label = if busy {
                    "Exporting…"
                } else if kind == 0 {
                    "Export PDF"
                } else {
                    "Export images"
                };
                let b = egui::Button::new(RichText::new(label).color(t.accent_text).font(theme::bold(13.0)))
                    .fill(t.accent)
                    .corner_radius(15.0)
                    .min_size(vec2(110.0, 30.0));
                if ui.add_enabled(!busy && shots > 0, b).clicked() {
                    app.start_export();
                }
            });
        });
        if let Some(msg) = app.export_status() {
            ui.add_space(4.0);
            ui.label(RichText::new(msg).font(theme::font(11.5)).color(t.text_dim));
        }
    } else {
        if kind == 2 {
            title_row(app, ui, t);
            ui.label(
                "Hidden slides are skipped during playback. Their contents remain embedded in the HTML file.",
            );
        }
        ui.add_space(4.0);
        let label = match kind {
            2 => "Export standalone HTML",
            3 => "Export folder",
            _ => "Export zip",
        };
        let b = egui::Button::new(RichText::new(label).color(t.accent_text).font(theme::bold(13.0)))
            .fill(t.accent)
            .corner_radius(15.0)
            .min_size(vec2(160.0, 30.0));
        if ui.add(b).clicked() {
            app.export_archive(kind);
        }
        if let Some(msg) = app.export_status() {
            ui.add_space(6.0);
            ui.label(RichText::new(msg).font(theme::font(11.5)).color(t.text_dim));
        }
    }
}

/// The name a browser gives the exported page. Changed when the box is left, as one undo step.
fn title_row(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    let Some(d) = app.session.active() else { return };
    let (uid, current) = (d.uid, d.page_title().unwrap_or_default());
    let mut text = match &app.ui.page_title {
        Some((of, typed)) if *of == uid => typed.clone(),
        _ => current.clone(),
    };
    let label = ui.label(RichText::new("Title").font(theme::font(12.0)).color(t.text));
    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY)).labelled_by(label.id);
    if r.changed() {
        app.ui.page_title = Some((uid, text.clone()));
    }
    if r.lost_focus() {
        app.ui.page_title = None;
        if !text.trim().is_empty()
            && text != current
            && let Ok(title) = lythos_engine::cmd::file::DeckTitle::new(&text)
        {
            app.run_typed(title);
        }
    }
    ui.add_space(6.0);
}

fn export_preview(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    let kind = app.ui.export.kind;
    if kind > 2 {
        return;
    }
    let unit = if kind == 2 { "Shot" } else { "Page" };
    ui.label(RichText::new("Preview").font(theme::bold(12.0)).color(t.text));
    let shots = app.session.active().map_or(0, |d| d.live.shots.len());
    let w = 152.0;
    let h = w * crate::app::height_over_width(app.session.active());
    ui.add_space(6.0);
    egui::Grid::new("export-preview").spacing([12.0, 8.0]).show(ui, |ui| {
        for i in 0..shots.min(9) {
            ui.vertical(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                app.thumbs.paint(ui, t, i, r, 2.0, None);
                ui.label(RichText::new(format!("{unit} {}", i + 1)).font(theme::font(10.5)).color(t.text_dim));
            });
            if i % 3 == 2 {
                ui.end_row();
            }
        }
    });
    if shots > 9 {
        ui.label(
            RichText::new(format!("{} more {}s", shots - 9, unit.to_lowercase()))
                .font(theme::font(11.0))
                .color(t.text_dim),
        );
    }
}

fn settings_page(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    ui.label(RichText::new("Settings").font(theme::bold(20.0)).color(t.text));
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.card_border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 4))
        .show(ui, |ui| {
            ui.set_width(520.0);
            if let Some(i) = option_row(ui, t, "Theme", &crate::state::UiState::THEMES, app.ui.theme_mode) {
                app.ui.set_theme(i);
            }
            let mut o = app.present.opts.clone();
            if let Some(v) = toggle_row(ui, t, "Hold audience window while typing", o.hold_while_typing) {
                o.hold_while_typing = v;
            }
            if let Some(i) = option_row(
                ui,
                t,
                "Audience display",
                &["This display", "Display to the right"],
                usize::from(o.audience_display),
            ) {
                o.audience_display = i as u8;
            }
            app.present.opts = o;
        });
}

fn ago(then: u64, now: u64) -> String {
    let s = now.saturating_sub(then);
    match s {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        86_400..=172_799 => "yesterday".to_owned(),
        _ => format!("{} days ago", s / 86_400),
    }
}

fn recent_page(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Recent").font(theme::bold(18.0)).color(t.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !app.session.recent.items.is_empty() && ui.button("Clear list").clicked() {
                app.session.recent.clear();
            }
        });
    });
    ui.add_space(10.0);
    let items = app.session.recent.items.clone();
    if items.is_empty() {
        ui.label(RichText::new("Decks you open or save appear here.").font(theme::font(13.0)).color(t.text_dim));
        return;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut open = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for item in &items {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().min(640.0), 52.0), Sense::click());
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Open {}", item.title))
            });
            ui.painter().rect(
                r,
                CornerRadius::same(6),
                if resp.hovered() { t.hover } else { t.card },
                Stroke::new(1.0, t.card_border),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                pos2(r.min.x + 14.0, r.min.y + 17.0),
                egui::Align2::LEFT_CENTER,
                &item.title,
                theme::bold(13.0),
                t.text,
            );
            ui.painter().text(
                pos2(r.min.x + 14.0, r.min.y + 36.0),
                egui::Align2::LEFT_CENTER,
                &item.path,
                theme::font(11.0),
                t.text_dim,
            );
            ui.painter().text(
                pos2(r.max.x - 14.0, r.min.y + 17.0),
                egui::Align2::RIGHT_CENTER,
                ago(item.at, now),
                theme::font(11.5),
                t.text_dim,
            );
            if resp.clicked() {
                open = Some(item.path.clone());
            }
            ui.add_space(6.0);
        }
    });
    if let Some(path) = open
        && app.open_recent(&path)
    {
        app.ui.backstage = false;
    }
}

fn template_tiles(ui: &mut Ui, t: &Tokens) -> Option<&'static str> {
    let mut template = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
        for theme in &lythos_web::THEMES {
            let (r, resp) = ui.allocate_exact_size(vec2(180.0, 128.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, theme.name));
            let art = Rect::from_min_size(r.min, vec2(180.0, 101.25));
            theme_art(ui.painter(), art, theme);
            ui.painter().rect_stroke(
                art,
                CornerRadius::same(4),
                Stroke::new(
                    if resp.hovered() { 2.0 } else { 1.0 },
                    if resp.hovered() { t.accent } else { t.card_border },
                ),
                egui::StrokeKind::Outside,
            );
            ui.painter().text(
                pos2(r.min.x, r.max.y - 9.0),
                egui::Align2::LEFT_CENTER,
                theme.name,
                theme::bold(12.5),
                t.text,
            );
            if resp.clicked() {
                template = Some(theme.id);
            }
        }
    });
    template
}

fn import_page(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    ui.label(RichText::new("Import").font(theme::bold(18.0)).color(t.text));
    ui.add_space(10.0);
    let mut template = template_tiles(ui, t).map(|id| json!(id));
    ui.add_space(18.0);
    if ui.button("Use a deck's template…").clicked()
        && let Some(p) = app.services.pick_open.as_mut().and_then(|pick| pick())
    {
        template = Some(json!({ "from": p }));
    }
    if let Some(template) = template {
        app.import_with_picker(template);
    }
}

fn new_page(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    ui.label(RichText::new("New").font(theme::bold(18.0)).color(t.text));
    ui.add_space(10.0);
    let template = template_tiles(ui, t);
    ui.add_space(18.0);
    let from_deck = ui.button("New from a deck…").clicked();
    if let Some(id) = template {
        app.run("file.new", json!({ "template": id }));
        app.ui.backstage = false;
    } else if from_deck && let Some(p) = app.services.pick_open.as_mut().and_then(|pick| pick()) {
        app.run("file.new", json!({ "template": { "from": p } }));
        app.ui.backstage = false;
    }
}

fn theme_art(p: &egui::Painter, r: Rect, theme: &lythos_web::Theme) {
    let colour = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    let [page, ink, accent] = theme.colours.map(colour);
    let part = |x: f32, y: f32, w: f32, h: f32, c: Color32| {
        let min = r.min + vec2(x * r.width(), y * r.height());
        p.rect_filled(Rect::from_min_size(min, vec2(w * r.width(), h * r.height())), 1.0, c);
    };
    p.rect_filled(r, 4.0, page);
    match theme.id {
        "pinboard" => part(0.0, 0.0, 1.0, 0.17, accent),
        "marigold" => part(0.08, 0.26, 0.84, 0.28, accent),
        "bookends" => {
            for y in [0.0, 0.92] {
                part(0.0, y, 0.5, 0.08, ink);
                part(0.5, y, 0.5, 0.08, accent);
            }
            part(0.08, 0.28, 0.84, 0.008, Color32::BLACK);
            part(0.08, 0.54, 0.84, 0.008, Color32::BLACK);
        }
        "harbour" => part(0.42, 0.2, 0.16, 0.08, ink),
        _ => part(0.4, 0.2, 0.2, 0.08, accent),
    }
    let heading = if theme.id == "bookends" { Color32::BLACK } else { ink };
    part(0.22, 0.36, 0.56, 0.11, heading);
    part(0.32, 0.65, 0.36, 0.05, ink.gamma_multiply(0.55));
}

fn about_page(ui: &mut Ui, t: &Tokens) {
    ui.label(RichText::new("Lythos").font(theme::bold(24.0)).color(t.text));
    ui.label(
        RichText::new(format!("Version {}", lythos_chrome::flavor::version()))
            .font(theme::font(12.0))
            .color(t.text_dim),
    );
    ui.add_space(10.0);
    for line in [
        "A native editor for 3D camera decks. One .lys file, edited live on a running page.",
        "Built on DeckCraft's window and widgets (MIT OR Apache-2.0), Chromium Embedded Framework (BSD), KaTeX (MIT) and Inter (OFL 1.1).",
        "See ATTRIBUTION.md for every asset and its licence.",
    ] {
        ui.label(RichText::new(line).font(theme::font(12.5)).color(t.text));
    }
}
