//! The deck's colours: what its `:root` defines, and the text colour menu that offers them.

use egui::{Color32, CornerRadius, Sense, Stroke, StrokeKind, Ui, vec2};

use crate::app::LythosApp;
use crate::scene::PALETTE;

/// `#RGB` or `#RRGGBB`.
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().strip_prefix('#')?;
    let h: String = match h.len() {
        3 => h.chars().flat_map(|c| [c, c]).collect(),
        6 => h.to_owned(),
        _ => return None,
    };
    let part = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// The palette variables the page defines in `:root`, each with the colour it gives them.
fn in_root(html: &str) -> Vec<(&'static str, &'static str, [u8; 3])> {
    let Some(rules) = html.split_once(":root{").or_else(|| html.split_once(":root {")).and_then(|(_, rest)| rest.split_once('}')) else {
        return Vec::new();
    };
    PALETTE
        .iter()
        .filter_map(|&(name, label, _)| {
            let value = rules.0.split(';').find_map(|d| d.split_once(':').filter(|(k, _)| k.trim() == name).map(|(_, v)| v))?;
            Some((name, label, parse_hex(value)?))
        })
        .collect()
}

/// The open deck's palette as it was written; the reference deck's where it defines none.
pub fn deck_colours(app: &LythosApp) -> Vec<(&'static str, &'static str, [u8; 3])> {
    let html = app.session.active().and_then(|d| d.archive.get("index.html")).map(|e| String::from_utf8_lossy(&e.bytes).into_owned());
    let found = html.map(|h| in_root(&h)).unwrap_or_default();
    if found.is_empty() { PALETTE.to_vec() } else { found }
}

/// A palette colour as it is now: the override if there is one.
pub fn current(app: &LythosApp, name: &str, authored: [u8; 3]) -> [u8; 3] {
    app.session.active().and_then(|d| d.stage.as_ref()?.vars.as_ref()?.get(name)).and_then(|v| parse_hex(v)).unwrap_or(authored)
}

/// What a text colour shows as: `var(--red)`, or a hex value.
pub fn shown(app: &LythosApp, value: &str) -> Option<Color32> {
    let rgb = match value.strip_prefix("var(").and_then(|v| v.strip_suffix(')')) {
        Some(name) => deck_colours(app).into_iter().find(|c| c.0 == name).map(|c| current(app, c.0, c.2)),
        None => parse_hex(value),
    }?;
    Some(Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
}

fn swatch(ui: &mut Ui, fill: Color32, name: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
    let edge = if resp.hovered() { ui.visuals().selection.stroke.color } else { ui.visuals().weak_text_color() };
    ui.painter().rect_filled(r, CornerRadius::same(3), fill);
    ui.painter().rect_stroke(r, CornerRadius::same(3), Stroke::new(if resp.hovered() { 2.0 } else { 1.0 }, edge), StrokeKind::Inside);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    resp.on_hover_text(name).clicked()
}

/// The text colour menu. Returns the value chosen: "" for the deck's own colour. A colour from
/// the palette is stored by name, so it changes with the palette.
pub fn menu(app: &LythosApp, ui: &mut Ui) -> Option<String> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (name, label, authored) in deck_colours(app) {
            let c = current(app, name, authored);
            if name != "--bg" && swatch(ui, Color32::from_rgb(c[0], c[1], c[2]), label) {
                picked = Some(format!("var({name})"));
            }
        }
        if swatch(ui, Color32::BLACK, "Black") {
            picked = Some("#000000".to_owned());
        }
        if swatch(ui, Color32::WHITE, "White") {
            picked = Some("#FFFFFF".to_owned());
        }
    });
    if ui.button("Automatic").clicked() {
        picked = Some(String::new());
    }
    ui.separator();
    // Any other colour. It is applied when the mouse is let go, so a drag is one change.
    let id = egui::Id::unique("text-colour-custom");
    let dragged: Option<Color32> = ui.data(|d| d.get_temp(id));
    let mut c = dragged.unwrap_or_else(|| app.ui.text_colour.as_deref().and_then(|v| shown(app, v)).unwrap_or(Color32::from_rgb(0x2B, 0x6C, 0xB0)));
    if egui::color_picker::color_picker_color32(ui, &mut c, egui::color_picker::Alpha::Opaque) {
        ui.data_mut(|d| d.insert_temp(id, c));
    } else if let Some(c) = dragged
        && !ui.input(|i| i.pointer.any_down())
    {
        ui.data_mut(|d| d.remove_temp::<Color32>(id));
        picked = Some(hex([c.r(), c.g(), c.b()]));
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_is_read_from_the_pages_root_rule() {
        let c = in_root("<style>:root{--bg:#FFF;--ink: #14161a ;--red:#094183;--odd:red}</style>");
        assert_eq!(
            c.iter().map(|x| (x.0, x.2)).collect::<Vec<_>>(),
            [("--bg", [255, 255, 255]), ("--ink", [0x14, 0x16, 0x1a]), ("--red", [9, 0x41, 0x83])]
        );
        assert!(in_root("<p>no rules</p>").is_empty());
    }
}
