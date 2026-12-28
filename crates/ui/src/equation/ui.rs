//! Equation editing UI: LaTeX strip, live crop preview, ribbon tab, macros dialog, inline popover and pane tab.

use std::time::{Duration, Instant};

use egui::text::{CCursor, CCursorRange};
use egui::{Color32, RichText, Stroke, vec2};
use lythos_model::Kind;
use serde_json::json;

use super::syntax::{
    STRUCTURES, SYMBOLS, auto_close, command_prefix, completions, err_range, error_line, glyph_of, highlight,
    matching, next_placeholder, parse_hint, structure_glyph,
};
use super::{Latex, Status};
use crate::app::LythosApp;
use crate::theme::{self, Tokens};

pub const PANEL_HEIGHT: f32 = 80.0;
const PANEL_INSET: i8 = 6;
const HEADER_HEIGHT: f32 = 20.0;
const ACTIONS_WIDTH: f32 = 140.0;
const COLUMN_GAP: f32 = 12.0;

// Keep the bridge responsive to every edit. Only the presentation of a parse
// failure waits for a pause, since unfinished commands are normal while typing.
const HINT_DELAY: Duration = Duration::from_millis(850);

fn panel_hint(l: &Latex, ctx: &egui::Context, now: Instant) -> Option<String> {
    let Status::Err { message, pos, .. } = &l.status else {
        return None;
    };
    let Some(at) = l.parse_error_at else {
        return Some(message.clone());
    };
    if !l.settled() {
        return None;
    }
    let remaining = HINT_DELAY.saturating_sub(now.saturating_duration_since(at));
    if !remaining.is_zero() {
        ctx.request_repaint_after(remaining);
        return None;
    }
    Some(parse_hint(message, *pos))
}

pub fn insert_template(app: &mut LythosApp, text: &str) {
    let Some(l) = app.eq.latex.as_mut() else { return };
    let chars: Vec<char> = l.source.chars().collect();
    let (a, b) = l.select.take().unwrap_or((l.caret, l.caret));
    let at = a.min(b).min(chars.len());
    let end = a.max(b).min(chars.len());
    let mut out: String = chars[..at].iter().collect();
    out.push_str(text);
    out.extend(&chars[end..]);
    let first = text.find("\\square").map(|byte| text[..byte].chars().count());
    l.select =
        Some(first.map_or((at + text.chars().count(), at + text.chars().count()), |f| {
            (at + f, at + f + "\\square".len())
        }));
    l.source = out;
    l.prev = l.source.clone();
    l.focus = true;
}

pub fn panel(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(height) = app.eq.latex.as_ref().map(|l| l.height) else {
        return;
    };
    egui::Panel::bottom("lythos-latex-strip")
        .default_size(height)
        .size_range(PANEL_HEIGHT..=420.0)
        .resizable(true)
        .frame(egui::Frame::new().fill(tk.canvas).inner_margin(egui::Margin::symmetric(12, PANEL_INSET)))
        .show(ui, |ui| panel_body(app, ui, tk));
    // Let the renderer work on this keystroke before the next logic tick.
    app.request_preview();
}

fn panel_body(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let width = ui.available_width();
    let preview_w = (width * 0.22).clamp(128.0, 270.0);
    let main_w = (width - preview_w - ACTIONS_WIDTH - 2.0 * COLUMN_GAP).max(1.0);
    let h = ui.available_height();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(COLUMN_GAP, 4.0);
        let column = egui::Layout::top_down(egui::Align::Min);
        ui.allocate_ui_with_layout(vec2(main_w, h), column, |ui| {
            ui.set_width(main_w);
            panel_editor(app, ui, tk);
        });
        ui.allocate_ui_with_layout(vec2(preview_w, h), column, |ui| {
            ui.set_width(preview_w);
            ui.horizontal(|ui| {
                ui.set_min_height(HEADER_HEIGHT);
                ui.label(RichText::new("Preview").font(theme::bold(12.0)).color(tk.text));
            });
            preview(app, ui, tk);
        });
        ui.allocate_ui_with_layout(vec2(ACTIONS_WIDTH, h), column, |ui| {
            ui.set_width(ACTIONS_WIDTH);
            ui.add_space(HEADER_HEIGHT + ui.spacing().item_spacing.y);
            panel_actions(app, ui, tk);
        });
    });
}

/// The last good preview is a crop of the stage frame.
fn preview(app: &LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some((slide, block)) = app.eq.latex.as_ref().map(|l| (l.slide, l.block)) else {
        return;
    };
    let crop = app.session.active().and_then(|d| {
        let r = crate::bridge::rect_of(&d.live.rects, &lythos_engine::Target::Block { slide, block })?;
        let size = crate::stage_size(d);
        let tex = app.tex_ref()?;
        let (w, h) = (f64::from(size.w), f64::from(size.h));
        let uv = egui::Rect::from_min_max(
            egui::pos2((r.x / w) as f32, (r.y / h) as f32),
            egui::pos2(((r.x + r.w) / w) as f32, ((r.y + r.h) / h) as f32),
        );
        Some((tex, uv, (r.w / r.h.max(1.0)) as f32))
    });
    let (frame, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
    ui.painter().rect(
        frame,
        6.0,
        Color32::from_rgb(0xF4, 0xEC, 0xDC),
        egui::Stroke::new(1.0, tk.card_border),
        egui::StrokeKind::Inside,
    );
    match crop {
        Some((tex, uv, aspect)) => {
            let max = frame.shrink2(vec2(8.0, 6.0));
            let (w, h) = if max.width() / max.height() > aspect {
                (max.height() * aspect, max.height())
            } else {
                (max.width(), max.width() / aspect)
            };
            ui.painter().image(tex, egui::Rect::from_center_size(frame.center(), vec2(w, h)), uv, Color32::WHITE);
        }
        None => {
            ui.painter().text(
                frame.center(),
                egui::Align2::CENTER_CENTER,
                "shown on the stage",
                theme::font(11.0),
                tk.text_faint,
            );
        }
    }
}

fn panel_actions(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(l) = app.eq.latex.as_ref() else { return };
    let (slide, block, converting) = (l.slide, l.block, l.converting);
    let clean = l.clean.as_ref().is_some_and(|(t, _)| *t == l.source);
    let (confirm, revert) = ui
        .allocate_ui_with_layout(ui.available_size(), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let label = if converting { "Accept" } else { "Done" };
            let confirm = ui.add_enabled(
                !converting || clean,
                egui::Button::new(RichText::new(label).color(tk.accent_text).font(theme::bold(13.0)))
                    .fill(tk.accent)
                    .min_size(vec2(68.0, 28.0)),
            );
            let confirm = if converting { confirm } else { confirm.on_hover_text("Escape, or click the stage") };
            let revert = ui.add(egui::Button::new("Revert").min_size(vec2(64.0, 28.0)));
            (confirm.clicked(), revert.clicked())
        })
        .inner;
    if revert {
        if app.eq.latex.as_ref().is_some_and(|l| app.session.active().is_none_or(|d| d.context() != l.context)) {
            app.eq.drop_panel();
            return;
        }
        let stored = if converting {
            String::new()
        } else {
            app.session.block(slide, block).and_then(|b| b.tex.clone()).unwrap_or_default()
        };
        if let Some(l) = app.eq.latex.as_mut() {
            l.source = stored.clone();
            l.prev = stored;
            l.caret = l.source.chars().count();
            l.select = Some((l.caret, l.caret));
            l.focus = true;
            l.status = Status::Idle;
            l.sent = String::new();
        }
    }
    if confirm && converting {
        app.accept_conversion();
    } else if confirm {
        app.close_latex();
    }
}

pub(crate) fn latex_source_id() -> egui::Id {
    egui::Id::unique("lythos-latex-source")
}

fn latex_caret(ui: &mut egui::Ui, tk: &Tokens) {
    let cursor = &mut ui.visuals_mut().text_cursor;
    cursor.blink = false;
    cursor.stroke = Stroke::new(2.0, tk.caret);
}

fn panel_editor(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(mut l) = app.eq.latex.take() else { return };
    let id = latex_source_id();
    let ctx = ui.ctx().clone();
    // The panel can appear between a double press on the stage and its
    // release. egui otherwise treats the release as a click outside the field.
    if app.eq.swallow_click && ctx.input(|i| i.pointer.primary_released()) {
        l.focus = true;
    }
    let selection = l.select.take();
    if let Some((a, b)) = selection {
        let mut st = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
        st.store(&ctx, id);
        l.caret = b;
    }
    let prefix = command_prefix(&l.source, l.caret);
    let comps = prefix.as_ref().map(|(_, p)| completions(p)).unwrap_or_default();
    let focused = ctx.memory(|m| m.has_focus(id));
    // Keys the editor must not see: completion navigation and Tab between placeholders.
    let (mut accept, mut tab_next) = (false, false);
    if focused {
        ctx.input_mut(|i| {
            if !comps.is_empty() {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                    l.pick = (l.pick + 1) % comps.len();
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                    l.pick = (l.pick + comps.len() - 1) % comps.len();
                }
                accept = i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            } else {
                tab_next = i.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
            }
        });
    }
    let hint = panel_hint(&l, &ctx, Instant::now());
    let title = ui
        .horizontal(|ui| {
            ui.set_min_height(HEADER_HEIGHT);
            ui.spacing_mut().item_spacing.x = 8.0;
            let title = ui.label(RichText::new("LaTeX").font(theme::bold(12.0)).color(tk.text)).id;
            if let Some(message) = &hint {
                ui.add(
                    egui::Label::new(RichText::new(message).font(theme::font(12.0)).color(tk.text_dim)).truncate(),
                )
                .on_hover_text(error_line(&l.status));
            } else if focused && !comps.is_empty() {
                egui::ScrollArea::horizontal()
                    .min_scrolled_width(0.0)
                    .max_height(HEADER_HEIGHT)
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if let Some(index) = completion_items(ui, tk, &comps, l.pick) {
                                l.pick = index;
                                l.focus = true;
                                accept = true;
                            }
                        });
                    });
            } else if l.converting {
                ui.add(
                    egui::Label::new(
                        RichText::new("Review conversion").font(theme::font(11.0)).color(tk.text_dim),
                    )
                    .truncate(),
                );
            }
            title
        })
        .inner;
    let err = hint.and_then(|_| err_range(&l.status, l.source.chars().count()));
    let pair = matching(&l.source, l.caret);
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
        let err = err.filter(|_| text.as_str() == l.sent);
        let mut job = highlight(text.as_str(), tk, err, pair, 14.0);
        job.wrap.max_width = wrap;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let avail = ui.available_height();
    let out = egui::ScrollArea::vertical()
        .min_scrolled_height(0.0)
        .max_height(avail)
        .animated(false)
        .show(ui, |ui| {
            latex_caret(ui, tk);
            let editor = egui::TextEdit::multiline(&mut l.source)
                .id(id)
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(2)
                .min_size(vec2(0.0, avail))
                .margin(egui::Margin::symmetric(7, 4))
                .layouter(&mut layouter)
                .hint_text("Type LaTeX, e.g. f(x) = \\int_0^\\infty e^{-tx}\\,dt");
            // Treat the opening click as part of this focus request. Restore
            // normal click-away behavior immediately after drawing the field.
            if l.focus {
                ui.memory_mut(|m| {
                    m.request_focus_with_filter(id, editor.get_event_filter());
                    m.set_focus_surrender(id, egui::SurrenderFocusOn::Never);
                });
            }
            let out = editor.show(ui);
            if l.focus {
                ui.memory_mut(|m| m.set_focus_surrender(id, m.options.input_options.surrender_focus_on));
            }
            // TextEdit scrolls on keystrokes, but a selection set before show()
            // is already in its state and won't register as a cursor movement.
            if selection.is_some()
                && let Some(range) = out.cursor_range
            {
                let rect = out.galley.pos_from_cursor(range.primary).translate(out.galley_pos.to_vec2());
                ui.scroll_to_rect(rect.expand(2.0), None);
            }
            out
        })
        .inner;
    egui::Response::clone(&out.response).labelled_by(title);
    l.focus = false;
    l.caret = out.cursor_range.map_or(l.caret, |c| c.primary.index.into());
    if accept && let (Some((from, _)), Some((name, _))) = (prefix.as_ref(), comps.get(l.pick)) {
        let chars: Vec<char> = l.source.chars().collect();
        let mut s: String = chars[..*from].iter().collect();
        s.push_str(name);
        s.extend(&chars[l.caret.min(chars.len())..]);
        l.caret = from + name.chars().count();
        l.source = s;
        l.prev = l.source.clone();
        l.select = Some((l.caret, l.caret));
        l.pick = 0;
    } else if out.response.changed() {
        if let Some((at, close)) = auto_close(&l.prev, &l.source) {
            let chars: Vec<char> = l.source.chars().collect();
            let mut s: String = chars[..at].iter().collect();
            s.push_str(&close);
            s.extend(&chars[at..]);
            l.source = s;
            l.select = Some((at, at));
            l.caret = at;
        } else if out.galley.text().is_empty() && !l.source.is_empty() {
            // The first paste over the hint uses the empty layout for one pass.
            l.select = Some((l.caret, l.caret));
        }
        l.prev = l.source.clone();
        l.pick = 0;
    } else if tab_next && let Some((a, b)) = next_placeholder(&l.source, l.caret) {
        l.select = Some((a, b));
    }
    if l.select.is_some() {
        ctx.request_repaint();
    }
    let escape = focused && ctx.input(|i| i.key_pressed(egui::Key::Escape));
    app.eq.latex = Some(l);
    if escape {
        app.close_latex();
    }
}

fn completion_items(ui: &mut egui::Ui, tk: &Tokens, comps: &[(&str, &str)], pick: usize) -> Option<usize> {
    let mut chosen = None;
    for (i, (name, glyph)) in comps.iter().enumerate() {
        let label = if glyph.is_empty() { (*name).to_owned() } else { format!("{glyph}  {name}") };
        let t = RichText::new(label).font(egui::FontId::monospace(12.0)).color(if i == pick {
            tk.accent_text
        } else {
            tk.text
        });
        let b = egui::Button::new(t)
            .fill(if i == pick { tk.accent } else { tk.card })
            .min_size(vec2(0.0, HEADER_HEIGHT));
        let r = ui.add(b);
        if r.clicked() {
            chosen = Some(i);
        }
        if i == pick && !ui.clip_rect().contains_rect(r.rect) {
            r.scroll_to_me(None);
        }
    }
    ui.label(RichText::new("Tab or Enter accepts").font(theme::font(11.0)).color(tk.text_faint));
    chosen
}

pub fn equation_target(app: &LythosApp) -> Option<(usize, usize, bool)> {
    if let Some(l) = app.eq.latex.as_ref() {
        return Some((l.slide, l.block, false));
    }
    let t = app.selected_block()?;
    let b = app.session.block(t.slide, t.block)?;
    match b.kind() {
        Kind::Tex => Some((t.slide, t.block, false)),
        Kind::Html if b.html.as_deref().is_some_and(lythos_model::is_legacy_equation) => {
            Some((t.slide, t.block, true))
        }
        _ => None,
    }
}

pub fn use_snippet(app: &mut LythosApp, text: &str) {
    if app.eq.latex.is_none() {
        if let Some((s, b, false)) = equation_target(app) {
            app.open_latex(s, b);
        } else {
            return;
        }
    }
    insert_template(app, text);
}

pub fn ribbon(app: &mut LythosApp, ui: &mut egui::Ui) {
    use lythos_chrome::icons::Icon;
    use lythos_chrome::widgets::{big_button, big_button_ex, group, rows, small_button, spinner};
    let tk = Tokens::get(ui.ctx());
    let target = equation_target(app);
    let live = matches!(target, Some((_, _, false)));
    let legacy = matches!(target, Some((_, _, true)));
    let ctx = ui.ctx().clone();
    let (display, boxed, size_px) = target
        .and_then(|(s, b, _)| {
            let d = app.session.active()?;
            let blk = d.block(s, b)?;
            let px = d.font_px(s, b);
            Some((
                blk.display.unwrap_or(true),
                blk.tex.as_deref().is_some_and(|t| t.trim_start().starts_with("\\boxed{")),
                px,
            ))
        })
        .unwrap_or((true, false, None));
    group(ui, |ui| {
        if big_button(ui, Icon::InkToMath, "Edit LaTeX", live).on_hover_text("Open the LaTeX panel").clicked()
            && let Some((s, b, _)) = target
        {
            app.open_latex(s, b);
        }
        rows(ui, |ui| {
            if small_button(ui, Icon::Copy, "Copy LaTeX", live, false).clicked() {
                app.copy_latex(&ctx);
            }
            if small_button(ui, Icon::Macros, "Macros", app.session.active().is_some(), false)
                .on_hover_text("Names for formulas the whole deck can use")
                .clicked()
            {
                let current = app
                    .session
                    .active()
                    .and_then(|d| d.stage())
                    .and_then(|s| s.macros.clone())
                    .unwrap_or_default();
                app.eq.macros_text =
                    Some(current.iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join("\n"));
            }
            if small_button(ui, Icon::ConvertSmartArt, "Convert", legacy, false)
                .on_hover_text("Turn this hand-written equation into LaTeX")
                .clicked()
                && let Some((s, b, _)) = target
            {
                app.convert_equation(s, b);
            }
            if small_button(ui, Icon::ConvertSmartArt, "Convert all", app.session.active().is_some(), false)
                .on_hover_text("Turn every hand-written equation in the deck into LaTeX")
                .clicked()
            {
                app.convert_all_equations();
            }
        });
    });
    group(ui, |ui| {
        rows(ui, |ui| {
            ui.horizontal(|ui| {
                if small_button(ui, Icon::Equation, "Display", live, display).clicked()
                    && let Some((s, b, _)) = target
                {
                    set_display(app, s, b, true);
                }
                if small_button(ui, Icon::Symbol, "Inline", live, !display).clicked()
                    && let Some((s, b, _)) = target
                {
                    set_display(app, s, b, false);
                }
            });
            ui.horizontal(|ui| {
                if let Some(v) = spinner(ui, "eqsize", "Size", size_px.map_or(0.0, f64::round), 2.0, " px", 70.0)
                    .filter(|_| live)
                    && let Some((s, b, _)) = target
                {
                    app.run("format.size", json!({ "target": { "slide": s, "block": b }, "px": v }));
                }
                if small_button(ui, Icon::ShapeOutline, "Boxed", live, boxed).clicked() {
                    toggle_boxed(app, boxed);
                }
            });
        });
    });
    group(ui, |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("Structures").font(theme::font(11.0)).color(tk.text_dim));
            ui.horizontal(|ui| {
                for (label, tex) in STRUCTURES {
                    let r = ui.add_enabled(
                        live,
                        egui::Button::new(RichText::new(structure_glyph(label)).font(theme::font(14.0)))
                            .min_size(vec2(26.0, 24.0)),
                    );
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, live, label));
                    if r.on_hover_text(label).clicked() {
                        use_snippet(app, tex);
                    }
                }
            });
        });
    });
    group(ui, |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("Symbols").font(theme::font(11.0)).color(tk.text_dim));
            ui.horizontal(|ui| {
                for cmd in ["\\alpha", "\\pm", "\\le", "\\to", "\\infty"] {
                    let g = glyph_of(cmd);
                    if ui
                        .add_enabled(
                            live,
                            egui::Button::new(RichText::new(g).font(theme::font(14.0))).min_size(vec2(26.0, 24.0)),
                        )
                        .on_hover_text(cmd)
                        .clicked()
                    {
                        use_snippet(app, cmd);
                    }
                }
                symbol_menu(app, ui, &tk, live);
            });
        });
    });
    group(ui, |ui| {
        let centred =
            target.and_then(|(s, b, _)| app.session.block(s, b)?.style_value("textAlign")) == Some("center");
        rows(ui, |ui| {
            if small_button(ui, Icon::AlignLeft, "Align left", live, !centred).clicked()
                && let Some((s, b, _)) = target
            {
                app.run("format.align", json!({ "target": { "slide": s, "block": b }, "value": "left" }));
            }
            if small_button(ui, Icon::AlignCenter, "Align centre", live, centred).clicked()
                && let Some((s, b, _)) = target
            {
                app.run("format.align", json!({ "target": { "slide": s, "block": b }, "value": "center" }));
            }
        });
        if big_button_ex(
            ui,
            Icon::SelectionPane,
            "Format Pane",
            app.session.active().is_some(),
            false,
            !app.ui.pane_hidden,
        )
        .0
        .clicked()
        {
            app.ui.pane_hidden = !app.ui.pane_hidden;
        }
    });
}

fn symbol_menu(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, enabled: bool) {
    ui.add_enabled_ui(enabled, |ui| {
        ui.menu_button("Symbols", |ui| {
            for (name, items) in SYMBOLS {
                ui.label(RichText::new(name).font(theme::bold(11.0)).color(tk.text_dim));
                ui.horizontal_wrapped(|ui| {
                    ui.set_max_width(320.0);
                    for cmd in items {
                        let g = glyph_of(cmd);
                        let label = if g.is_empty() { (*cmd).to_owned() } else { g.to_owned() };
                        if ui
                            .add(
                                egui::Button::new(RichText::new(label).font(theme::font(15.0)))
                                    .min_size(vec2(28.0, 26.0)),
                            )
                            .on_hover_text(*cmd)
                            .clicked()
                        {
                            use_snippet(app, cmd);
                            ui.close();
                        }
                    }
                });
            }
        });
    });
}

fn set_display(app: &mut LythosApp, slide: usize, block: usize, display: bool) {
    let Some(tex) = app.session.block(slide, block).and_then(|b| b.tex.clone()) else {
        return;
    };
    if app.eq.latex.is_none() {
        app.open_latex(slide, block);
    }
    let src = tex;
    if let Some(l) = app.eq.latex.as_mut() {
        l.sent.clear();
        l.source = src;
    }
    app.run("block.tex", json!({ "target": { "slide": slide, "block": block }, "tex": app.eq.latex.as_ref().map(|l| l.source.clone()).unwrap_or_default(), "display": display, "html": current_inner(app, slide, block) }));
}

fn current_inner(app: &LythosApp, slide: usize, block: usize) -> String {
    let h = app.session.block(slide, block).and_then(|b| b.html.clone()).unwrap_or_default();
    match (h.find('>'), h.rfind("</div>")) {
        (Some(a), Some(z)) if a < z => h[a + 1..z].to_owned(),
        _ => h,
    }
}

fn toggle_boxed(app: &mut LythosApp, boxed: bool) {
    let Some(l) = app.eq.latex.as_mut() else {
        if let Some((s, b, false)) = equation_target(app) {
            app.open_latex(s, b);
            toggle_boxed(app, boxed);
        }
        return;
    };
    let t = l.source.trim();
    let new = if boxed {
        t.strip_prefix("\\boxed{").and_then(|r| r.strip_suffix('}')).unwrap_or(t).to_owned()
    } else {
        format!("\\boxed{{{t}}}")
    };
    l.source = new;
    l.prev = l.source.clone();
}

pub fn macros_dialog(app: &mut LythosApp, ctx: &egui::Context, tk: &Tokens) {
    let Some(mut text) = app.eq.macros_text.take() else {
        return;
    };
    let (mut apply, mut cancel) = (false, false);
    egui::Window::new("Macros").collapsible(false).resizable(true).default_width(420.0).show(ctx, |ui| {
        let lid = ui
            .label(RichText::new("One per line: \\name = expansion").font(theme::font(12.0)).color(tk.text_dim))
            .id;
        ui.add(
            egui::TextEdit::multiline(&mut text)
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(6)
                .hint_text("\\tr = \\operatorname{tr}"),
        )
        .labelled_by(lid);
        ui.horizontal(|ui| {
            apply = ui.button("Apply").clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    if apply {
        app.apply_macros(&text);
    } else if !cancel {
        app.eq.macros_text = Some(text);
    }
}

pub fn inline_popover(app: &mut LythosApp, ctx: &egui::Context, tk: &Tokens) {
    let Some(mut p) = app.eq.popover.take() else { return };
    let (mut commit, mut cancel) = (false, false);
    egui::Window::new("Inline maths")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 140.0))
        .show(ctx, |ui| {
            latex_caret(ui, tk);
            let lid = ui
                .label(RichText::new("LaTeX for the inline equation").font(theme::font(11.0)).color(tk.text_dim))
                .id;
            let r = ui
                .add(
                    egui::TextEdit::singleline(&mut p.source)
                        .code_editor()
                        .desired_width(360.0)
                        .hint_text("x^2 + y^2"),
                )
                .labelled_by(lid);
            r.request_focus();
            if r.changed() {
                p.error = None;
            }
            let comps = command_prefix(&p.source, p.source.chars().count())
                .map(|(_, w)| completions(&w))
                .unwrap_or_default();
            if !comps.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    if let Some(i) = completion_items(ui, tk, &comps, usize::MAX)
                        && let Some((from, _)) = command_prefix(&p.source, p.source.chars().count())
                    {
                        p.source = p.source.chars().take(from).chain(comps[i].0.chars()).collect();
                        p.error = None;
                    }
                });
            }
            if let Some(e) = &p.error {
                ui.label(RichText::new(parse_hint(e, None)).font(theme::font(12.0)).color(tk.text_dim))
                    .on_hover_text(e);
            }
            commit = ctx.input(|i| i.key_pressed(egui::Key::Enter));
            cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        });
    app.eq.popover = Some(p);
    if cancel {
        app.eq.popover = None;
    } else if commit {
        app.commit_inline_popover();
    }
}

pub fn pane_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, slide: usize, block: usize) {
    use lythos_chrome::widgets::segmented;
    let Some(d) = app.session.active() else { return };
    let Some(blk) = d.block(slide, block) else { return };
    let src = blk.tex.as_deref().unwrap_or_default();
    let display = blk.display.unwrap_or(true);
    let colour = blk.style_value("color").unwrap_or("#1D1A17").to_owned();
    let centred = blk.style_value("textAlign") == Some("center");
    let dm_w = d.stage_dimensions().w;
    let px = d.font_px(slide, block);
    let shown: String =
        if src.is_empty() { "(empty: Edit LaTeX)".into() } else { src.chars().take(240).collect() };
    let boxed = src.trim_start().starts_with("\\boxed{");
    let target = json!({ "slide": slide, "block": block });
    ui.label(RichText::new("Maths").font(theme::bold(12.0)).color(tk.text));
    crate::pane::row(ui, tk, "Form", |ui, _| {
        if let Some(i) = segmented(ui, &["Display", "Inline"], usize::from(!display), true)
            && (i == 0) != display
        {
            set_display(app, slide, block, i == 0);
        }
    });
    crate::pane::row(ui, tk, "Size", |ui, lid| {
        let mut v = px.unwrap_or(0.0);
        let r =
            ui.add(egui::DragValue::new(&mut v).range(8.0..=300.0).suffix(" px").max_decimals(0)).labelled_by(lid);
        if r.drag_stopped() || (r.lost_focus() && r.changed()) {
            app.run("format.size", json!({ "target": target, "px": v }));
        }
    });
    crate::pane::row(ui, tk, "Scales with window", |ui, _| {
        let pct = px.map_or(0.0, |p| p / dm_w * 100.0);
        ui.label(RichText::new(format!("{pct:.1} % of width")).font(theme::font(12.0)).color(tk.text));
    });
    crate::pane::row(ui, tk, "Colour", |ui, _| {
        let mut c = crate::colour::parse_hex(&colour).unwrap_or([0x1D, 0x1A, 0x17]);
        ui.label(RichText::new(colour.to_uppercase()).font(theme::font(12.0)).color(tk.text));
        if ui.color_edit_button_srgb(&mut c).changed() {
            app.run("format.colour", json!({ "target": target, "value": crate::colour::hex(c) }));
        }
    });
    crate::pane::row(ui, tk, "Boxed", |ui, _| {
        if let Some(i) = segmented(ui, &["Off", "On"], usize::from(boxed), true)
            && (i == 1) != boxed
        {
            toggle_boxed_at(app, slide, block, boxed);
        }
    });
    crate::pane::row(ui, tk, "Align", |ui, _| {
        if let Some(i) = segmented(ui, &["Left", "Centre"], usize::from(centred), true) {
            app.run("format.align", json!({ "target": target, "value": if i == 0 { "left" } else { "center" } }));
        }
    });
    ui.add_space(4.0);
    ui.label(RichText::new("Source").font(theme::bold(12.0)).color(tk.text));
    egui::Frame::new()
        .fill(tk.card)
        .stroke(egui::Stroke::new(1.0, tk.card_border))
        .corner_radius(5)
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if ui
                .add(
                    egui::Label::new(RichText::new(shown).font(egui::FontId::monospace(12.0)).color(tk.text))
                        .sense(egui::Sense::click()),
                )
                .on_hover_text("Edit LaTeX")
                .clicked()
            {
                app.open_latex(slide, block);
            }
        });
    ui.add_space(6.0);
    if let Some(t) = app.selected_block() {
        crate::pane::position_tab(app, ui, tk, &t);
        ui.add_space(4.0);
        crate::pane::entrance_tab(app, ui, tk, &t);
    }
}

fn toggle_boxed_at(app: &mut LythosApp, slide: usize, block: usize, boxed: bool) {
    app.open_latex(slide, block);
    toggle_boxed(app, boxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lythos_engine::EditContext;

    #[test]
    fn parser_hints_wait_for_a_pause_and_belong_only_to_the_current_input() {
        let context = EditContext { document: 1, revision: 2 };
        let mut l = Latex::new(context, 0, 0, r"\fra".into(), r"\fra".into(), false);
        let at = Instant::now();
        let ctx = egui::Context::default();
        l.status = Status::Err {
            message: r"KaTeX parse error: Undefined control sequence: \fra".into(),
            pos: Some(0),
            len: 4,
        };
        l.parse_error_at = Some(at);
        assert_eq!(panel_hint(&l, &ctx, at + HINT_DELAY - Duration::from_millis(1)), None);
        assert_eq!(panel_hint(&l, &ctx, at + HINT_DELAY).as_deref(), Some("Check the command near character 1"));
        l.source.push('c');
        assert_eq!(panel_hint(&l, &ctx, at + HINT_DELAY), None);
        l.parse_error_at = None;
        l.status = Status::Err { message: "Equation unsaved".into(), pos: None, len: 0 };
        assert_eq!(panel_hint(&l, &ctx, at).as_deref(), Some("Equation unsaved"));
    }
}
