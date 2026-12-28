use egui::{Align2, CornerRadius, Margin, Stroke, vec2};

use crate::theme::{self, Tokens};

const SHOW_MS: f64 = 8000.0;

pub struct Toast {
    pub text: String,
    pub at: f64,
    pub error: bool,
}

impl Toast {
    pub fn info(text: impl Into<String>) -> Self {
        Toast { text: text.into(), at: crate::clock::now_ms(), error: false }
    }
    pub fn error(text: impl Into<String>) -> Self {
        Toast { text: text.into(), at: crate::clock::now_ms(), error: true }
    }
}

pub fn show(toast: &mut Option<Toast>, ctx: &egui::Context) {
    let Some(t) = toast.as_ref() else { return };
    if crate::clock::now_ms() - t.at > SHOW_MS {
        *toast = None;
        return;
    }
    let tk = Tokens::get(ctx);
    let text = t.text.clone();
    let error = t.error;
    let mut close = false;
    egui::Area::new(egui::Id::unique("lythos-toast"))
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -44.0))
        .order(egui::Order::Tooltip)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(if error {
                    egui::Color32::from_rgb(0x8E, 0x1F, 0x0E)
                } else {
                    egui::Color32::from_rgb(0x33, 0x33, 0x33)
                })
                .stroke(Stroke::new(1.0, tk.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(14, 9))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_max_width(560.0);
                        ui.label(egui::RichText::new(&text).font(theme::font(13.0)).color(egui::Color32::WHITE));
                        // Drawn, not typed: the font has no cross, and the icon is white on either theme.
                        let (rect, r) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::click());
                        if r.hovered() {
                            ui.painter().rect_filled(rect, 4.0, egui::Color32::from_white_alpha(40));
                        }
                        lythos_chrome::icons::paint(
                            ui.painter(),
                            rect.shrink(2.0),
                            lythos_chrome::icons::Icon::Close,
                            egui::Color32::WHITE,
                            false,
                        );
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Dismiss"));
                        if r.on_hover_text("Dismiss").clicked() {
                            close = true;
                        }
                    });
                });
        });
    if close {
        *toast = None;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(500));
}
