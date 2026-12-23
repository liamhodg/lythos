//! Renders a strip of the forked widgets to a PNG: `cargo run -p lythos-chrome --example ribbon_strip -- out.png`.
use egui::vec2;
use lythos_chrome::icons::Icon;
use lythos_chrome::theme::{self, Tokens};
use lythos_chrome::widgets::{big_button_ex, group, rows, small_button};

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "ribbon.png".into());
    let mut h = egui_kittest::Harness::builder().with_size(vec2(900.0, 110.0)).with_pixels_per_point(2.0).build_ui(|ui| {
        theme::install_fonts(ui.ctx());
        let t = Tokens::light();
        theme::apply(ui.ctx(), &t);
        ui.horizontal(|ui| {
            group(ui, |ui| {
                big_button_ex(ui, Icon::Paste, "Paste", true, true, false);
                rows(ui, |ui| {
                    small_button(ui, Icon::Cut, "Cut", true, false);
                    small_button(ui, Icon::Copy, "Copy", true, false);
                    small_button(ui, Icon::FormatPainter, "Format", true, false);
                });
            });
            group(ui, |ui| {
                big_button_ex(ui, Icon::NewSlide, "New Slide", true, true, false);
            });
        });
    });
    h.run();
    match h.render() {
        Ok(img) => {
            let _ = img.save(&out);
            println!("wrote {out}");
        }
        Err(e) => println!("render failed: {e}"),
    }
}
