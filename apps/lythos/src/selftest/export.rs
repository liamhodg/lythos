use super::{Run, save};
use lythos_ui::LythosApp;
use serde_json::json;

// The `export` scenario: export a 31-page PDF and a standalone HTML file from the reference deck, then
// play the standalone file on its own.

fn count(hay: &[u8], needle: &[u8]) -> usize {
    hay.windows(needle.len()).filter(|w| *w == needle).count()
}

pub(super) fn export_all(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 8.0 => {
            app.ui.export.resolution = std::env::var("LYTHOS_EXPORT_RES").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            let out = run.dir.join("export.pdf");
            app.start_export_to(out);
            run.mark = t;
            run.step = 1;
        }
        1 if !app.export_busy() && t > run.mark + 2.0 => {
            eprintln!("[export] {} after {:.1} s", app.export_status().unwrap_or_default(), t - run.mark);
            let pdf = std::fs::read(run.dir.join("export.pdf")).unwrap_or_default();
            if count(&pdf, b"/Count 31") > 0 {
                eprintln!("[export] throughput {:.3} shots/s", 31.0 / (t - run.mark));
            }
            eprintln!(
                "[export] pdf: {} bytes · /Count 31: {} · '(Stieltjes' runs: {} · outlines: {}",
                pdf.len(),
                count(&pdf, b"/Count 31"),
                count(&pdf, b"(Stieltjes"),
                count(&pdf, b"/Outlines")
            );
            let html = run.dir.join("export.html");
            let r = app.run("export.html", json!({ "to": html }));
            eprintln!("[export] html: {r:?}");
            // Play the standalone file by itself: a deck holding nothing but that page.
            let bytes = std::fs::read(&html).unwrap_or_default();
            let mut a = lythos_engine::archive::Archive::default();
            let _ = a.set("index.html", bytes, 0);
            let doc = lythos_engine::DocState::new(a, Default::default(), None, "standalone".into(), true);
            app.session.add_document(doc);
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 12.0 => {
            let d = app.session.active();
            eprintln!("[export] standalone: shots listed {:?} · errors {:?}", d.map(|d| d.live.shots.len()), d.map(|d| d.live.errors.clone()));
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 5.0 => {
            save(app, &run.dir, "export-standalone.png");
            app.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 4;
        }
        _ => {}
    }
}

// The `blank` scenario: export one slide again and again, some times straight after an edit while
// thumbnails are redrawing, and keep every picture so blank ones can be found.

const N: usize = 12;

pub(super) fn blank(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let ready = app.session.active().is_some_and(|d| d.live.ready);
    let shot = std::env::var("LYTHOS_FREEZE_SHOT").ok().and_then(|v| v.parse().ok()).unwrap_or(6usize);
    match run.step {
        0 if t > 6.0 && ready && app.thumbs.remaining() == 0 => {
            app.run("nav.goto", json!({ "shot": shot, "travel": false }));
            app.ui.export.kind = 1;
            app.ui.export.range = 2;
            app.ui.export.resolution = 0;
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 3.0 && !app.export_busy() => {
            if run.sub >= N {
                app.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                run.step = 99;
                return;
            }
            // Odd runs follow an edit, so the thumbnail page is busy while the export draws.
            if run.sub % 2 == 1 {
                app.run("block.text", json!({ "target": { "slide": 2, "block": 1 }, "html": format!("Edit {}", run.sub) }));
            }
            app.start_export_to(run.dir.join(format!("b{:02}.png", run.sub)));
            run.sub += 1;
            run.mark = t;
        }
        _ => {}
    }
}

// The `freezex` scenario: export one slide several ways to see what a frozen picture depends on.
// Pictures: unfrozen twice at the poster time, frozen twice at the poster time, frozen at the
// end time.

pub(super) fn freezex(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let ready = app.session.active().is_some_and(|d| d.live.ready);
    let shot = std::env::var("LYTHOS_FREEZE_SHOT").ok().and_then(|v| v.parse().ok()).unwrap_or(6usize);
    // Phases: step n exports picture n once the previous export has finished.
    const PLAN: [(&str, bool, usize); 6] = [("u1", false, 0), ("u2", false, 0), ("f1", true, 0), ("f2", true, 0), ("f3", true, 1), ("f4", true, 2)];
    match run.step {
        0 if t > 6.0 && ready && app.thumbs.remaining() == 0 => {
            app.run("nav.goto", json!({ "shot": shot, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 3.0 => {
            app.ui.export.kind = 1;
            app.ui.export.range = 2;
            app.ui.export.resolution = 0;
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 1.0 && !app.export_busy() => {
            let Some((name, frozen, moment)) = PLAN.get(run.sub).copied() else {
                app.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                run.step = 99;
                return;
            };
            if frozen && run.sub == 2 {
                let r = app.run("shot.set", json!({ "set": { "tOff": 1.0, "tMax": 1.0 } }));
                eprintln!("[freezex] freeze -> {r:?}");
                run.mark = t;
                run.step = 3;
                return;
            }
            start(app, run, name, moment, t);
        }
        // Wait for the reload after the freeze, then export.
        3 if t > run.mark + 5.0 => {
            let (name, _, moment) = PLAN[run.sub];
            start(app, run, name, moment, t);
        }
        _ => {}
    }
}

fn start(app: &mut LythosApp, run: &mut Run, name: &str, moment: usize, t: f32) {
    app.ui.export.moment = moment;
    app.start_export_to(run.dir.join(format!("{name}.png")));
    eprintln!("[freezex] exporting {name} (moment {moment})");
    run.sub += 1;
    run.mark = t;
    run.step = 2;
}
