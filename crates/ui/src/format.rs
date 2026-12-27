//! Text controls in the Format pane. Ribbon controls live in `tabs`.

use egui::{Color32, RichText, vec2};
use lythos_model::Kind;
use serde_json::{Value, json};

use crate::app::LythosApp;
use crate::theme::{self, Tokens};

/// The one selected text block, if the selection is exactly that.
#[derive(Clone, Debug, PartialEq)]
pub struct TextTarget {
    pub slide: usize,
    pub block: usize,
    pub kind: Kind,
}

pub fn text_target(app: &LythosApp) -> Option<TextTarget> {
    let d = app.session.active()?;
    let [lythos_engine::Target::Block { slide, block }] = d.selection.targets.as_slice() else { return None };
    let kind = d.block(*slide, *block)?.kind();
    Some(TextTarget { slide: *slide, block: *block, kind })
}

/// The Text tab of the Format pane. Fields commit on Enter or when they lose focus.
pub fn text_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(t) = text_target(app) else { return };
    let Some(d) = app.session.active() else { return };
    let block = d.text.as_ref().map(|x| x.slides[t.slide].blocks[t.block].clone()).unwrap_or_default();
    let dm_w = d.stage.as_ref().and_then(|s| s.stage.as_ref()).map_or(1600.0, |s| s.w);
    let rect_font = d.live.rects.blocks.iter().find(|b| b.index == t.block).and_then(|b| b.font_px);
    let style = block.style.clone().unwrap_or_default();
    let stored_px = style.get("fontSize").and_then(|v| v.strip_suffix("vw")?.parse::<f64>().ok()).map(|vw| vw / 100.0 * dm_w);
    let px = stored_px.or(rect_font);
    let family = style.get("fontFamily").cloned().unwrap_or_default();
    let fonts = app.page_fonts.clone();
    let line_h = style.get("lineHeight").cloned().unwrap_or_default();
    let colour = style.get("color").cloned().unwrap_or_default();
    let content = crate::equation::to_source(
        &match t.kind {
            Kind::Tag => block.tag.clone(),
            Kind::Title => block.title.clone(),
            Kind::Text => block.text.clone(),
            Kind::Html => block.html.clone(),
            _ => None,
        }
        .unwrap_or_default(),
    );
    let mut typed: Option<String> = None;
    let mut convert = false;
    let hand_written = [block.title.as_deref(), block.text.as_deref(), block.html.as_deref()]
        .into_iter()
        .flatten()
        .any(|h| lythos_model::is_legacy_equation(h) || !lythos_model::legacy_inlines(h).is_empty());
    let kind_name = |k: Kind| match k {
        Kind::Tag => "Tag",
        Kind::Title => "Title",
        Kind::Text => "Paragraph",
        Kind::Html => "HTML",
        Kind::Tex => "Equation",
        Kind::Img => "Picture",
        Kind::Unknown => "Unknown",
    };
    let target = json!({ "slide": t.slide, "block": t.block });
    let mut run: Vec<(&'static str, Value)> = Vec::new();
    let editable_kind = matches!(t.kind, Kind::Tag | Kind::Title | Kind::Text | Kind::Html) && app.editing.is_none();

    ui.label(RichText::new("Block").font(theme::bold(12.0)).color(tk.text));
    crate::pane::row(ui, tk, "Kind", &mut |ui, lid| {
        let combo = egui::ComboBox::from_id_salt("kind").selected_text(kind_name(t.kind)).show_ui(ui, |ui| {
            for (k, name) in [("tag", "Tag"), ("title", "Title"), ("text", "Paragraph"), ("html", "HTML")] {
                if ui.selectable_label(kind_name(t.kind) == name, name).clicked() && kind_name(t.kind) != name && editable_kind {
                    run.push(("block.kind", json!({ "target": target, "kind": k })));
                }
            }
        });
        combo.response.labelled_by(lid);
    });
    let content_label = ui.label(RichText::new("Content").font(theme::font(12.0)).color(tk.text_dim));
    let id = egui::Id::unique("fmt-content").with((t.slide, t.block, content.len()));
    let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| content.clone());
    let r = ui
        .add_enabled(editable_kind, egui::TextEdit::multiline(&mut text).desired_rows(3).desired_width(f32::INFINITY))
        .labelled_by(content_label.id);
    ui.data_mut(|d| d.insert_temp(id, text.clone()));
    if r.lost_focus() && text != content {
        typed = Some(text.clone());
        ui.data_mut(|d| d.remove_temp::<String>(id));
    }
    if hand_written
        && ui.button("Convert equations to LaTeX").on_hover_text("Turns every hand-written equation in the deck into a LaTeX one").clicked()
    {
        convert = true;
    }
    ui.add_space(6.0);
    ui.label(RichText::new("Font").font(theme::bold(12.0)).color(tk.text));
    // While the block is edited in place the page owns it: the fields wait for the edit to end.
    let inline = matches!(t.kind, Kind::Title | Kind::Text | Kind::Tag) && app.editing.is_none();
    let any_kind = app.editing.is_none();
    crate::pane::row(ui, tk, "Family", &mut |ui, lid| {
        let id = egui::Id::unique("fmt-family").with((t.slide, t.block));
        let shown = if family.is_empty() {
            "Deck font".to_owned()
        } else {
            family.split(',').next().unwrap_or("").trim().trim_matches(['"', '\'']).to_owned()
        };
        ui.add_enabled_ui(inline, |ui| {
            let combo = egui::ComboBox::from_id_salt(id).width(150.0).selected_text(shown).show_ui(ui, |ui| {
                for f in family_choices(&fonts) {
                    if ui.selectable_label(false, &f).clicked() {
                        run.push(("format.font", json!({ "target": target, "family": css_family(&f) })));
                    }
                }
            });
            combo.response.labelled_by(lid);
        });
        if font_missing(&family, &fonts) {
            ui.label(RichText::new("⚠").color(egui::Color32::from_rgb(0xC0, 0x80, 0x00))).on_hover_text(format!(
                "{} is not in this deck, so the page uses a fallback.",
                family.split(',').next().unwrap_or("").trim().trim_matches(['"', '\''])
            ));
        }
    });
    crate::pane::row(ui, tk, "Size", &mut |ui, lid| {
        let id = egui::Id::unique("fmt-size").with((t.slide, t.block));
        let mut v = ui.data_mut(|d| d.get_temp::<f64>(id)).unwrap_or_else(|| px.unwrap_or(0.0));
        let r = ui.add_enabled(any_kind, egui::DragValue::new(&mut v).range(6.0..=400.0).suffix(" px").speed(0.5).max_decimals(1)).labelled_by(lid);
        ui.data_mut(|d| d.insert_temp(id, v));
        if (r.drag_stopped() || r.lost_focus()) && px.is_none_or(|p| (p - v).abs() > 0.05) && v >= 6.0 {
            run.push(("format.size", json!({ "target": target, "px": v })));
            ui.data_mut(|d| d.remove_temp::<f64>(id));
        } else if !r.dragged() && !r.has_focus() {
            ui.data_mut(|d| d.remove_temp::<f64>(id));
        }
    });
    if let Some(vw) = style.get("fontSize") {
        ui.label(RichText::new(format!("Scales with window: {vw} of width")).font(theme::font(11.0)).color(tk.text_faint));
    }
    crate::pane::row(ui, tk, "Line height", &mut |ui, lid| {
        let id = egui::Id::unique("fmt-lh").with((t.slide, t.block));
        let mut v = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| line_h.clone());
        let r = ui.add_enabled(inline, egui::TextEdit::singleline(&mut v).hint_text("deck default").desired_width(80.0)).labelled_by(lid);
        ui.data_mut(|d| d.insert_temp(id, v.clone()));
        if r.lost_focus() && v != line_h {
            match v.trim().parse::<f64>() {
                Ok(n) => run.push(("format.line_height", json!({ "target": target, "value": n }))),
                Err(_) if v.trim().is_empty() => run.push(("block.style", json!({ "target": target, "unset": ["lineHeight"] }))),
                Err(_) => app.toast = Some(crate::toast::Toast::error("Line height is a number such as 1.12")),
            }
        }
    });
    crate::pane::row(ui, tk, "Colour", &mut |ui, lid| {
        let id = egui::Id::unique("fmt-col").with((t.slide, t.block));
        let mut v = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| colour.clone());
        if let Some(c) = parse_hex(&v) {
            let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 3.0, c);
        }
        let r = ui.add_enabled(any_kind, egui::TextEdit::singleline(&mut v).hint_text("#1D1A17").desired_width(90.0)).labelled_by(lid);
        ui.data_mut(|d| d.insert_temp(id, v.clone()));
        if r.lost_focus() && v != colour && !v.trim().is_empty() {
            run.push(("format.colour", json!({ "target": target, "value": v.trim() })));
        }
    });
    for (id, p) in run {
        app.run(id, p);
    }
    if let Some(text) = typed {
        app.commit_content(t.slide, t.block, t.kind, &text);
    }
    if convert {
        app.convert_all_equations();
    }
}

fn parse_hex(s: &str) -> Option<Color32> {
    let [r, g, b] = crate::colour::parse_hex(s)?;
    Some(Color32::from_rgb(r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_colours_parse_in_both_lengths_and_reject_the_rest() {
        assert_eq!(parse_hex("#B3301A"), Some(Color32::from_rgb(0xB3, 0x30, 0x1A)));
        assert_eq!(parse_hex("#fff"), Some(Color32::from_rgb(255, 255, 255)));
        assert_eq!(parse_hex("red"), None);
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#zzzzzz"), None);
    }
}

/// A named font the page has neither declared nor can be expected to find on the computer: the
/// page falls back, as CSS does, and the field says so.
/// The fonts a block can use: those the page declares, then the generic families.
fn family_choices(page: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in page.iter().map(|f| f.trim().trim_matches(['"', '\'']).to_owned()).chain(["serif", "sans-serif", "monospace"].map(String::from)) {
        if !f.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&f)) {
            out.push(f);
        }
    }
    out
}

/// A family name as CSS: names with spaces are quoted, and a generic family follows as fallback.
fn css_family(name: &str) -> String {
    if matches!(name, "serif" | "sans-serif" | "monospace") { name.to_owned() } else { format!("'{name}', serif") }
}

fn font_missing(family: &str, declared: &[String]) -> bool {
    const GENERIC: [&str; 12] = [
        "serif",
        "sans-serif",
        "monospace",
        "cursive",
        "fantasy",
        "system-ui",
        "ui-serif",
        "ui-sans-serif",
        "ui-monospace",
        "inherit",
        "initial",
        "unset",
    ];
    const COMMON: [&str; 14] = [
        "helvetica",
        "helvetica neue",
        "arial",
        "times",
        "times new roman",
        "georgia",
        "courier",
        "courier new",
        "menlo",
        "monaco",
        "verdana",
        "tahoma",
        "trebuchet ms",
        "sf pro",
    ];
    let Some(first) = family.split(',').next().map(|f| f.trim().trim_matches(['"', '\'']).to_ascii_lowercase()) else { return false };
    if first.is_empty() || first.starts_with("var(") || GENERIC.contains(&first.as_str()) || COMMON.contains(&first.as_str()) {
        return false;
    }
    !declared.iter().any(|d| d.trim_matches(['"', '\'']).eq_ignore_ascii_case(&first))
}

#[cfg(test)]
mod font_tests {
    use super::font_missing;

    #[test]
    fn a_font_the_page_does_not_have_is_flagged_and_known_ones_are_not() {
        let declared = vec!["Schola".to_owned(), "LMRoman".to_owned()];
        assert!(font_missing("\"Futura Condensed\", sans-serif", &declared));
        assert!(!font_missing("Schola, serif", &declared));
        assert!(!font_missing("serif", &declared));
        assert!(!font_missing("Helvetica", &declared));
        assert!(!font_missing("", &declared));
        assert!(!font_missing("var(--body)", &declared));
    }
}
