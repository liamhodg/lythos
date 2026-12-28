use egui::{Color32, RichText, vec2};
use lythos_model::Kind;
use serde_json::{Value, json};

use crate::app::LythosApp;
use crate::pane::{draft_px, draft_text, row};
use crate::theme::{self, Tokens};

pub(crate) fn text_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, t: &crate::app::SelectedBlock) {
    let Some(d) = app.session.active() else { return };
    let Some(block) = d.block(t.slide, t.block) else { return };
    let px = d.font_px(t.slide, t.block);
    let family = block.style_value("fontFamily").unwrap_or_default();
    let line_h = block.style_value("lineHeight").unwrap_or_default();
    let colour = block.style_value("color").unwrap_or_default();
    let Some((_, source)) = block.editable_text() else { return };
    let content = crate::equation::to_source(source);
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
    let editable_kind = !app.edit.is_active();

    ui.label(RichText::new("Block").font(theme::bold(12.0)).color(tk.text));
    row(ui, tk, "Kind", |ui, lid| {
        let combo = egui::ComboBox::from_id_salt("kind").selected_text(kind_name(t.kind)).show_ui(ui, |ui| {
            for (k, name) in [("tag", "Tag"), ("title", "Title"), ("text", "Paragraph"), ("html", "HTML")] {
                if ui.selectable_label(kind_name(t.kind) == name, name).clicked()
                    && kind_name(t.kind) != name
                    && editable_kind
                {
                    run.push(("block.kind", json!({ "target": target, "kind": k })));
                }
            }
        });
        combo.response.labelled_by(lid);
    });
    let field_id = |name| egui::Id::unique(name).with((d.uid, t.slide, t.block));
    let content_label = ui.label(RichText::new("Content").font(theme::font(12.0)).color(tk.text_dim));
    let id = field_id("fmt-content");
    let typed = draft_text(ui, id, &content, |ui, text| {
        ui.add_enabled(editable_kind, egui::TextEdit::multiline(text).desired_rows(3).desired_width(f32::INFINITY))
            .labelled_by(content_label.id)
    });
    let convert = hand_written
        && ui
            .button("Convert equations to LaTeX")
            .on_hover_text("Turns every hand-written equation in the deck into a LaTeX one")
            .clicked();
    ui.add_space(6.0);
    ui.label(RichText::new("Font").font(theme::bold(12.0)).color(tk.text));
    // While the block is edited in place the page owns it: the fields wait for the edit to end.
    let inline = matches!(t.kind, Kind::Title | Kind::Text | Kind::Tag) && !app.edit.is_active();
    row(ui, tk, "Family", |ui, lid| {
        let id = field_id("fmt-family");
        let shown = if family.is_empty() { "Deck font" } else { first_family(family) };
        ui.add_enabled_ui(inline, |ui| {
            let combo = egui::ComboBox::from_id_salt(id).width(150.0).selected_text(shown).show_ui(ui, |ui| {
                for f in family_choices(&app.renderer.page_fonts) {
                    if ui.selectable_label(false, &f).clicked() {
                        run.push(("format.font", json!({ "target": target, "family": css_family(&f) })));
                    }
                }
            });
            combo.response.labelled_by(lid);
        });
        if font_missing(family, &app.renderer.page_fonts) {
            ui.label(RichText::new("⚠").color(egui::Color32::from_rgb(0xC0, 0x80, 0x00)))
                .on_hover_text(format!("{shown} is not in this deck, so the page uses a fallback."));
        }
    });
    row(ui, tk, "Size", |ui, lid| {
        if let Some(v) = draft_px(ui, field_id("fmt-size"), px, |ui, v| {
            ui.add_enabled(
                editable_kind,
                egui::DragValue::new(v).range(6.0..=400.0).suffix(" px").speed(0.5).max_decimals(1),
            )
            .labelled_by(lid)
        })
        .filter(|v| *v >= 6.0)
        {
            run.push(("format.size", json!({ "target": target, "px": v })));
        }
    });
    if let Some(vw) = block.style_value("fontSize") {
        ui.label(
            RichText::new(format!("Scales with window: {vw} of width"))
                .font(theme::font(11.0))
                .color(tk.text_faint),
        );
    }
    row(ui, tk, "Line height", |ui, lid| {
        if let Some(v) = draft_text(ui, field_id("fmt-lh"), line_h, |ui, v| {
            ui.add_enabled(inline, egui::TextEdit::singleline(v).hint_text("deck default").desired_width(80.0))
                .labelled_by(lid)
        }) {
            match v.trim().parse::<f64>() {
                Ok(n) => run.push(("format.line_height", json!({ "target": target, "value": n }))),
                Err(_) if v.trim().is_empty() => {
                    run.push(("block.style", json!({ "target": target, "unset": ["lineHeight"] })))
                }
                Err(_) => app.toast = Some(crate::toast::Toast::error("Line height is a number such as 1.12")),
            }
        }
    });
    row(ui, tk, "Colour", |ui, lid| {
        if let Some(v) = draft_text(ui, field_id("fmt-col"), colour, |ui, v| {
            if let Some(c) = parse_hex(v) {
                let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 3.0, c);
            }
            ui.add_enabled(editable_kind, egui::TextEdit::singleline(v).hint_text("#1D1A17").desired_width(90.0))
                .labelled_by(lid)
        })
        .filter(|v| !v.trim().is_empty())
        {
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

fn family_choices(page: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in page
        .iter()
        .map(|f| f.trim().trim_matches(['"', '\'']).to_owned())
        .chain(["serif", "sans-serif", "monospace"].map(String::from))
    {
        if !f.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&f)) {
            out.push(f);
        }
    }
    out
}

fn css_family(name: &str) -> String {
    if matches!(name, "serif" | "sans-serif" | "monospace") { name.to_owned() } else { format!("'{name}', serif") }
}

pub(crate) fn first_family(family: &str) -> &str {
    family.split(',').next().unwrap_or_default().trim().trim_matches(['"', '\''])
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
    let first = first_family(family).to_ascii_lowercase();
    if first.is_empty()
        || first.starts_with("var(")
        || GENERIC.contains(&first.as_str())
        || COMMON.contains(&first.as_str())
    {
        return false;
    }
    !declared.iter().any(|d| d.trim_matches(['"', '\'']).eq_ignore_ascii_case(&first))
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
