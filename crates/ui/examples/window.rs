//! Renders the whole window to a PNG, headless:
//! `cargo run -p lythos-ui --example window -- <out.png> [tab] [select-block]`
use egui::vec2;
use lythos_engine::ShotInfo;
use lythos_ui::{LythosApp, NullStage, Services};
use serde_json::json;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "window.png".into());
    let tab = args.next();
    let select = args.next();
    let latex = args.next();
    let fixture = format!("{}/../../fixtures/free-decompression-v3.lys", env!("CARGO_MANIFEST_DIR"));
    let mut app = LythosApp::new(Box::new(NullStage::default()), Services::default());
    app.run("file.open", json!({ "path": fixture }));
    let ctx = egui::Context::default();
    app.logic(&ctx);
    if let Some(uid) = app.session.active().map(|d| d.uid) {
        let mut card = 0usize;
        let shots: Vec<ShotInfo> = (0..31)
            .map(|i| {
                let same = i == 4;
                if i > 0 && !same {
                    card += 1;
                }
                ShotInfo { key: format!("shot{i}"), same, card, poster: 7.0, ..Default::default() }
            })
            .collect();
        app.session.stage_ready(uid, shots, 2, vec!["st".into(), "riemann".into()]);
        app.session.stage_nav(uid, 6);
    }
    if let Some(t) = tab {
        match t.as_str() {
            "info" => {
                app.ui.backstage = true;
                app.ui.backstage_page = lythos_ui::backstage::Page::Info;
            }
            "export" => {
                app.ui.backstage = true;
                app.ui.backstage_page = lythos_ui::backstage::Page::Export;
            }
            "sorter" => app.ui.view = lythos_ui::state::ViewMode::Sorter,
            _ => app.ui.tab = Box::leak(t.into_boxed_str()),
        }
    }
    if let Some(s) = select {
        let n: usize = s.parse().unwrap_or(1);
        app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": n }] }));
    }
    if latex.as_deref() == Some("gallery") {
        app.ui.gallery_open = true;
    } else if latex.is_some() {
        app.insert_equation();
        if let Some(l) = app.eq.latex.as_mut() {
            l.source = "m(z) = \\fra{1}{n}\\,\\operatorname{tr}(A - zI)^{-1}".into();
        }
    }
    if std::env::var_os("DARK").is_some() {
        app.ui.brightness = lythos_chrome::theme::Brightness::Dark;
    }
    let mut h = egui_kittest::Harness::builder()
        .with_size(vec2(1500.0, 950.0))
        .with_pixels_per_point(1.5)
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    match h.render() {
        Ok(img) => {
            let _ = img.save(&out);
            println!("wrote {out}");
        }
        Err(e) => println!("render failed: {e}"),
    }
}
