//! Chat sidebar interface layout, composer and lightweight Markdown rendering.

use super::Line;
use crate::agent::Agent;
use crate::app::LythosApp;
use crate::theme::{self, Tokens};
use egui::RichText;

const SIZE: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Span {
    Plain,
    Bold,
    Code,
}

fn spans(line: &str) -> Vec<(Span, String)> {
    let mut out: Vec<(Span, String)> = Vec::new();
    let mut plain = String::new();
    let mut rest = line;
    let flush = |plain: &mut String, out: &mut Vec<(Span, String)>| {
        if !plain.is_empty() {
            out.push((Span::Plain, std::mem::take(plain)));
        }
    };
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("**")
            && let Some(end) = r.find("**").filter(|&e| e > 0)
        {
            flush(&mut plain, &mut out);
            out.push((Span::Bold, r[..end].to_owned()));
            rest = &r[end + 2..];
        } else if let Some(r) = rest.strip_prefix('`')
            && let Some(end) = r.find('`').filter(|&e| e > 0)
        {
            flush(&mut plain, &mut out);
            out.push((Span::Code, r[..end].to_owned()));
            rest = &r[end + 1..];
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    flush(&mut plain, &mut out);
    out
}

fn ink_of(tk: &Tokens) -> egui::Color32 {
    if tk.text.r() > 127 { egui::Color32::WHITE } else { egui::Color32::BLACK }
}

fn inline(ui: &mut egui::Ui, tk: &Tokens, text: &str, size: f32, colour: egui::Color32, bold_all: bool) {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    let ink = ink_of(tk);
    for (kind, t) in spans(text) {
        let (font, background) = match kind {
            Span::Plain if bold_all => (theme::bold(size), egui::Color32::TRANSPARENT),
            Span::Bold => (theme::bold(size), egui::Color32::TRANSPARENT),
            Span::Plain => (theme::font(size), egui::Color32::TRANSPARENT),
            Span::Code => (egui::FontId::monospace(size - 1.0), tk.text_field),
        };
        job.append(
            &t,
            0.0,
            TextFormat {
                font_id: font,
                color: if kind == Span::Bold { ink } else { colour },
                background,
                line_height: Some(size * 1.48),
                ..Default::default()
            },
        );
    }
    ui.add(egui::Label::new(job).wrap().selectable(true));
}

fn marker(ui: &mut egui::Ui, tk: &Tokens, text: &str) {
    ui.add(egui::Label::new(
        RichText::new(text).font(theme::font(SIZE)).color(tk.text_dim).line_height(Some(SIZE * 1.48)),
    ));
}

fn markdown(ui: &mut egui::Ui, tk: &Tokens, text: &str) {
    let ink = ink_of(tk);
    let mut fence: Option<Vec<&str>> = None;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            match fence.take() {
                Some(code) => {
                    egui::Frame::new()
                        .fill(tk.text_field)
                        .corner_radius(6.0)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(
                                    RichText::new(code.join("\n"))
                                        .font(egui::FontId::monospace(SIZE - 2.0))
                                        .color(tk.text),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        });
                    ui.add_space(4.0);
                }
                None => fence = Some(Vec::new()),
            }
            continue;
        }
        if let Some(code) = fence.as_mut() {
            code.push(line);
            continue;
        }
        let t = line.trim_end();
        let trimmed = t.trim_start();
        let indent = ((t.len() - trimmed.len()) / 2) as f32 * 12.0;
        if trimmed.is_empty() {
            ui.add_space(6.0);
        } else if let Some(h) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
            .or_else(|| trimmed.strip_prefix("# "))
        {
            ui.add_space(2.0);
            inline(ui, tk, h, SIZE + 1.0, ink, true);
        } else if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            ui.horizontal_top(|ui| {
                ui.add_space(indent + 4.0);
                marker(ui, tk, "•");
                ui.vertical(|ui| inline(ui, tk, item, SIZE, tk.text, false));
            });
        } else if let Some((n, item)) = trimmed
            .split_once(". ")
            .filter(|(n, _)| !n.is_empty() && n.len() < 3 && n.bytes().all(|b| b.is_ascii_digit()))
        {
            ui.horizontal_top(|ui| {
                ui.add_space(indent + 2.0);
                marker(ui, tk, &format!("{n}."));
                ui.vertical(|ui| inline(ui, tk, item, SIZE, tk.text, false));
            });
        } else if let Some(q) = trimmed.strip_prefix("> ") {
            ui.horizontal_top(|ui| {
                ui.add_space(4.0);
                ui.vertical(|ui| inline(ui, tk, q, SIZE, tk.text_dim, false));
            });
        } else {
            inline(ui, tk, trimmed, SIZE, tk.text, false);
        }
    }
    if let Some(code) = fence {
        ui.add(
            egui::Label::new(
                RichText::new(code.join("\n")).font(egui::FontId::monospace(SIZE - 2.0)).color(tk.text),
            )
            .wrap()
            .selectable(true),
        );
    }
}

pub fn panel(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    use lythos_chrome::icons::Icon;
    use lythos_chrome::widgets::small_button;
    ui.set_max_width(ui.available_width());
    let panel_rect = ui.max_rect();
    app.chat.panel_rect = Some(panel_rect);
    if ui.ctx().input(|i| !i.raw.hovered_files.is_empty()) {
        if app.file_pointer(ui.ctx()).is_none_or(|p| panel_rect.contains(p)) {
            ui.painter().rect_stroke(
                panel_rect.shrink(2.0),
                6.0,
                egui::Stroke::new(2.0, tk.accent),
                egui::StrokeKind::Inside,
            );
        }
        // No pointer events arrive during a drag; keep looking.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    ui.horizontal(|ui| {
        let mut agent = app.chat.agent;
        ui.add_enabled_ui(!app.chat.is_running(), |ui| {
            let chosen = egui::ComboBox::from_id_salt("chat-agent")
                .selected_text(RichText::new(agent.name()).font(theme::bold(SIZE + 2.0)).color(tk.text))
                .show_ui(ui, |ui| {
                    for a in Agent::ALL {
                        ui.selectable_value(&mut agent, a, a.name());
                    }
                });
            chosen.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Chat agent"));
        });
        app.set_chat_agent(agent);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if small_button(ui, Icon::Close, "Close", true, false).clicked() {
                app.ui.chat_open = false;
            }
            if ui.add_enabled(!app.chat.is_running(), egui::Button::new("New chat")).clicked() {
                app.new_chat();
            }
        });
    });
    ui.add_space(6.0);
    if app.chat.agent == Agent::Gemini {
        app.chat.picker.show(ui, app.chat.is_running());
    }
    egui::Panel::bottom("chat-composer")
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE)
        .show(ui, |ui| composer(app, ui, tk));
    egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut last_tool = false;
        for l in &app.chat.log {
            let is_tool = matches!(l, Line::Tool(_));
            if last_tool && !is_tool {
                ui.add_space(6.0);
            }
            last_tool = is_tool;
            match l {
                Line::User(t) => {
                    egui::Frame::new()
                        .fill(tk.text_field)
                        .corner_radius(10.0)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(RichText::new(t).font(theme::font(SIZE)).color(tk.text))
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                }
                Line::Assistant(t) => markdown(ui, tk, t),
                Line::Tool(t) => {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("· {t}")).font(theme::font(SIZE - 2.0)).color(tk.text_dim),
                        )
                        .truncate(),
                    );
                }
                Line::Note(t) => {
                    ui.add(
                        egui::Label::new(RichText::new(t).font(theme::font(SIZE - 1.5)).color(tk.text_dim))
                            .wrap()
                            .selectable(true),
                    );
                }
                Line::Error(t) => {
                    let red = egui::Color32::from_rgb(0xC0, 0x40, 0x30);
                    egui::Frame::new()
                        .fill(red.gamma_multiply(0.12))
                        .corner_radius(8.0)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(
                                egui::Label::new(RichText::new(t).font(theme::font(SIZE - 0.5)).color(red))
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                }
            }
            ui.add_space(if is_tool { 2.0 } else { 12.0 });
        }
        if app.chat.is_running() {
            let dots = ".".repeat(((ui.input(|i| i.time) * 2.5) as usize) % 4);
            ui.label(RichText::new(format!("Working{dots}")).font(theme::font(SIZE - 1.0)).color(tk.text_dim));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
    });
}

fn composer(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    use lythos_chrome::icons::Icon;
    use lythos_chrome::widgets::icon_toggle;
    ui.add_space(4.0);
    if let Some(why) = app.chat.conflict.clone() {
        ui.label(why);
        ui.horizontal(|ui| {
            if ui.button("Retry sync").clicked() {
                app.chat_import();
            }
            if ui.button("Discard staged edits").clicked() {
                app.chat.conflict = None;
                app.chat.dir = None;
                app.chat.baseline.clear();
            }
        });
    }
    let mut answer: Option<(usize, bool)> = None;
    for (i, e) in app.chat.embeds.iter().enumerate() {
        egui::Frame::new()
            .fill(tk.text_field)
            .stroke(egui::Stroke::new(1.0, tk.accent))
            .corner_radius(10.0)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let ask = format!("Embed \u{201c}{}\u{201d} on slide {}?", e.name, e.slide + 1);
                ui.add(egui::Label::new(RichText::new(ask).font(theme::font(SIZE)).color(tk.text)).wrap());
                ui.horizontal(|ui| {
                    if ui
                        .add(egui::Button::new(RichText::new("Yes").color(tk.accent_text)).fill(tk.accent))
                        .clicked()
                    {
                        answer = Some((i, true));
                    }
                    if ui.button("No").clicked() {
                        answer = Some((i, false));
                    }
                });
            });
        ui.add_space(4.0);
    }
    if !app.chat.embeds.is_empty() {
        // The pane takes a frame or two to make room for a new question.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
    if let Some((i, yes)) = answer {
        app.chat_answer_embed(i, yes);
    }
    let mut unqueue: Option<usize> = None;
    for (i, q) in app.chat.queue.iter().enumerate() {
        egui::Frame::new()
            .fill(tk.text_field)
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_toggle(ui, Icon::Close, &format!("Remove queued message {}", i + 1), true, false)
                            .clicked()
                        {
                            unqueue = Some(i);
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&q.text).font(theme::font(SIZE - 1.0)).color(tk.text_dim),
                                )
                                .truncate(),
                            );
                        });
                    });
                });
            });
        ui.add_space(3.0);
    }
    if let Some(i) = unqueue {
        app.chat.queue.remove(i);
    }
    let mut drop_at: Option<usize> = None;
    if !app.chat.attachments.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for (i, a) in app.chat.attachments.iter().enumerate() {
                egui::Frame::new()
                    .fill(tk.text_field)
                    .corner_radius(10.0)
                    .inner_margin(egui::Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&a.name).font(theme::font(SIZE - 1.0)).color(tk.text));
                        if icon_toggle(ui, Icon::Close, &format!("Remove {}", a.name), true, false).clicked() {
                            drop_at = Some(i);
                        }
                    });
            }
        });
        ui.add_space(4.0);
    }
    if let Some(i) = drop_at {
        app.chat.attachments.remove(i);
    }
    let id = egui::Id::unique("chat-input");
    let focused = ui.memory(|m| m.has_focus(id));
    let newline = ui.input(|i| {
        i.modifiers.shift
            || i.modifiers.alt
            || i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } if modifiers.shift || modifiers.alt))
    });
    let enter = focused
        && !newline
        && ui.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)
        });
    let mut send_clicked = false;
    egui::Frame::new()
        .fill(tk.text_field)
        .stroke(egui::Stroke::new(1.0, if focused { tk.accent } else { tk.card_border }))
        .corner_radius(12.0)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let r = egui::ScrollArea::vertical()
                .id_salt("chat-input-scroll")
                .max_height(150.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut app.chat.input)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .font(theme::font(SIZE))
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .lock_focus(true),
                    )
                })
                .inner;
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, "Message"));
            if r.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::V)) {
                app.chat_attach_clipboard();
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(app.services.pick_attachments.is_some(), egui::Button::new("Attach")).clicked()
                    && let Some(pick) = app.services.pick_attachments.as_mut()
                {
                    let files = pick();
                    app.chat_attach(files);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ready = !app.chat.input.trim().is_empty();
                    let label = if app.chat.is_running() { "Queue" } else { "Send" };
                    let b = egui::Button::new(RichText::new(label).color(if ready {
                        tk.accent_text
                    } else {
                        tk.text_dim
                    }))
                    .fill(if ready { tk.accent } else { tk.control });
                    send_clicked = ui.add_enabled(ready, b).clicked();
                    if app.chat.is_running() && ui.button("Stop").clicked() {
                        app.chat.stop();
                        app.chat.embeds.clear();
                        app.chat.log.push(Line::Note("Stopped.".into()));
                        // Stopping cancels unapplied work. Previously accepted batches remain undoable.
                        app.chat_unqueue();
                    }
                });
            });
        });
    if send_clicked || (enter && !app.chat.input.trim().is_empty()) {
        app.chat_send();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_split_into_bold_and_code_runs_and_leave_stray_markers_alone() {
        let r = spans("use **bold** and `code` here, 2 ** 3 and `open");
        assert_eq!(r[1], (Span::Bold, "bold".into()));
        assert_eq!(r[3], (Span::Code, "code".into()));
        assert_eq!(r.last().unwrap().1, " here, 2 ** 3 and `open");
    }
}
