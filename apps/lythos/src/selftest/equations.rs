use super::{Run, save};
use lythos_ui::LythosApp;
use serde_json::json;

// The `equations` scenario: type a formula key by key into the LaTeX panel, break it on purpose, convert
// the two hand-written equations of slide 7, and check `katex.css` comes and goes.

const FORMULA: &str = "m(z)=\\frac{1}{n}\\operatorname{tr}(A-zI)^{-1}";

fn has_css(app: &LythosApp) -> bool {
    app.session.active().is_some_and(|d| d.archive.contains("katex.css"))
}

fn status(app: &LythosApp) -> String {
    use lythos_ui::equation::{Status, error_line};
    match app.eq.latex.as_ref().map(|l| &l.status) {
        Some(Status::Ok { .. }) => "ready".into(),
        Some(e @ Status::Err { .. }) => error_line(e),
        _ => "waiting".into(),
    }
}

fn settled(app: &LythosApp) -> bool {
    app.eq.latex.as_ref().is_some_and(|l| l.settled())
}

pub(super) fn equations(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    run.frames += 1;
    match run.step {
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 4.0 => {
            eprintln!("[equations] katex.css before the first equation: {}", has_css(app));
            app.insert_equation();
            eprintln!("[equations] panel open: {} · katex.css now: {}", app.eq.latex.is_some(), has_css(app));
            run.mark = t;
            run.sub = 0;
            run.frames = 0;
            run.step = 2;
        }
        // One character per answer: each keystroke is typeset before the next is typed.
        2 if t > run.mark + 3.0 && settled(app) => {
            if run.sub > 0 {
                eprintln!("[equations] key {:>2} {:<46} → {} ({} frames)", run.sub, &FORMULA[..run.sub], status(app), run.frames);
            }
            if run.sub < FORMULA.len() {
                run.sub += 1;
                run.frames = 0;
                if let Some(l) = app.eq.latex.as_mut() {
                    l.source = FORMULA[..run.sub].to_owned();
                }
            } else {
                run.mark = t;
                run.step = 3;
            }
        }
        3 if t > run.mark + 1.5 => {
            save(app, &run.dir, "equations-typeset.png");
            if let Some(d) = app.session.active() {
                let html = d
                    .text
                    .as_ref()
                    .and_then(|x| x.slides.get(6))
                    .and_then(|s| s.blocks.iter().find(|b| b.tex.is_some()))
                    .and_then(|b| b.html.clone())
                    .unwrap_or_default();
                eprintln!("[equations] stored html has KaTeX: {} ({} bytes)", html.contains("class=\"katex\""), html.len());
            }
            // Break it: `\fra` is not a command.
            if let Some(l) = app.eq.latex.as_mut() {
                l.source = "m(z)=\\fra".to_owned();
            }
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 1.0 && settled(app) => {
            eprintln!("[equations] error status: {}", status(app));
            save(app, &run.dir, "equations-error.png");
            if let Some(l) = app.eq.latex.as_mut() {
                l.source = FORMULA.to_owned();
            }
            run.mark = t;
            run.step = 5;
        }
        5 if t > run.mark + 1.0 && settled(app) => {
            app.close_latex();
            app.convert_equation(6, 2);
            run.mark = t;
            run.step = 6;
        }
        6 if t > run.mark + 1.0 && settled(app) => {
            let src = app.eq.latex.as_ref().map(|l| l.source.clone()).unwrap_or_default();
            eprintln!("[equations] convert slide 7 block 2: {src} → {}", status(app));
            app.accept_conversion();
            app.convert_equation(6, 3);
            run.mark = t;
            run.step = 7;
        }
        7 if t > run.mark + 1.0 && settled(app) => {
            let src = app.eq.latex.as_ref().map(|l| l.source.clone()).unwrap_or_default();
            eprintln!("[equations] convert slide 7 block 3: {src} → {}", status(app));
            app.accept_conversion();
            run.mark = t;
            run.step = 8;
        }
        8 if t > run.mark + 2.0 => {
            app.run("select.clear", json!({}));
            save(app, &run.dir, "equations-converted.png");
            let kinds: Vec<_> = app
                .session
                .active()
                .and_then(|d| d.text.as_ref())
                .map(|x| x.slides[6].blocks.iter().map(|b| format!("{:?}", b.kind())).collect())
                .unwrap_or_default();
            eprintln!("[equations] slide 7 block kinds: {kinds:?}");
            // Delete every equation, save, and see the stylesheet go.
            let targets: Vec<_> = app
                .session
                .active()
                .and_then(|d| d.text.as_ref())
                .map(|x| {
                    x.slides
                        .iter()
                        .enumerate()
                        .flat_map(|(si, s)| {
                            s.blocks.iter().enumerate().filter(|(_, b)| b.tex.is_some()).map(move |(bi, _)| json!({ "slide": si, "block": bi }))
                        })
                        .collect()
                })
                .unwrap_or_default();
            eprintln!("[equations] equations: {} · katex.css while they exist: {}", targets.len(), has_css(app));
            app.run("block.delete", json!({ "targets": targets }));
            let out = run.dir.join("equations-after.lys");
            app.run("file.save_as", json!({ "path": out }));
            eprintln!("[equations] katex.css after deleting them and saving: {}", has_css(app));
            eprintln!("[equations] errors: {:?}", app.errors);
            app.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 9;
        }
        _ => {}
    }
}

// The `convert` scenario: turn the deck's hand-written equations into native LaTeX ones through
// the app's own typesetter, then save the result to `LYTHOS_CONVERT_OUT`.

fn tally(app: &mut LythosApp) -> String {
    let r = app.session.execute("inspect.equations", &json!({})).unwrap_or_default();
    let eqs = r["equations"].as_array().cloned().unwrap_or_default();
    let inline = eqs.iter().filter(|e| e["inline"] == true).count();
    format!("{} equations ({} display blocks, {} inline)", eqs.len(), eqs.len() - inline, inline)
}

pub(super) fn convert(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 8.0 => {
            eprintln!("[convert] before: {}", tally(app));
            app.convert_all_equations();
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 10.0 => {
            eprintln!("[convert] after: {}", tally(app));
            eprintln!("[convert] errors: {:?}", app.errors);
            let shot: u64 = std::env::var("LYTHOS_CONVERT_SHOT").ok().and_then(|v| v.parse().ok()).unwrap_or(6);
            app.run("nav.goto", json!({ "shot": shot, "travel": std::env::var_os("LYTHOS_CONVERT_PLAY").is_some() }));
            run.mark = t;
            run.step = 2;
        }
        2 if std::env::var_os("LYTHOS_CONVERT_PLAY").is_some() && run.sub < 4 && t > run.mark + 3.5 * (run.sub as f32 + 1.0) => {
            save(app, &run.dir, &format!("play-{}.png", run.sub));
            run.sub += 1;
        }
        2 if std::env::var_os("LYTHOS_CONVERT_PLAY").is_none() && t > run.mark + 5.0 || run.sub >= 4 => {
            save(app, &run.dir, "convert-shot6.png");
            eprintln!("[convert] drawn strings: {:?}", app.session.active().map(|d| d.live.strings.clone()));
            if let Some(out) = std::env::var_os("LYTHOS_CONVERT_OUT") {
                let r = app.run("file.save_as", json!({ "path": out.to_string_lossy() }));
                eprintln!("[convert] saved: {r:?}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 3;
        }
        _ => {}
    }
}
