use super::{Run, save};
use lythos_ui::LythosApp;
use serde_json::json;

// The `frames` scenario: every shot, at each time in `LYTHOS_FRAMES_TIMES` (seconds, comma
// separated; default 4,10), saved as `fNN-K.png`. Two builds of a deck are compared by comparing
// these images.

fn times() -> Vec<f32> {
    let parsed: Vec<f32> =
        std::env::var("LYTHOS_FRAMES_TIMES").ok().map(|v| v.split(',').filter_map(|s| s.trim().parse().ok()).collect()).unwrap_or_default();
    if parsed.is_empty() { vec![4.0, 10.0] } else { parsed }
}

pub(super) fn frames(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let shots = app.session.active().map_or(0, |d| d.live.shots.len());
    let at = times();
    match run.step {
        0 if t > 8.0 && shots > 0 => {
            app.ui.playing = false;
            eprintln!("[frames] {shots} shots, times {at:?}");
            app.run("nav.goto", json!({ "shot": run.sub, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 1.6 => {
            app.run("time.set", json!({ "t": at[run.edit_idx] }));
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 1.3 => {
            save(app, &run.dir, &format!("f{:02}-{}.png", run.sub, run.edit_idx));
            run.edit_idx += 1;
            run.mark = t;
            if run.edit_idx >= at.len() {
                run.edit_idx = 0;
                run.sub += 1;
                if run.sub >= shots {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    run.step = 9;
                } else {
                    app.run("nav.goto", json!({ "shot": run.sub, "travel": false }));
                    run.step = 1;
                }
            } else {
                run.step = 1;
            }
        }
        _ => {}
    }
}

// The `crash` scenario: sit on shot 6 and report the page's state every two seconds. A test
// kills the renderer process from outside; the page must come back on the same shot.

pub(super) fn crash(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            if std::env::var_os("LYTHOS_CRASH_PAUSED").is_some() {
                app.ui.playing = false;
                app.set_playing(false);
            }
            run.mark = t;
            run.listed0 = app.session.active().map_or(0, |d| d.live.listed);
            run.step = 1;
        }
        1 if t > run.mark + 2.0 => {
            let d = app.session.active();
            if d.is_some_and(|d| d.live.listed > run.listed0 && d.live.cur == 6 && d.live.ready) && !app.crash_stopped {
                eprintln!("[crash] reloaded at shot 6");
            }
            eprintln!("[crash] level {:?} note {:?}", d.map(|d| d.level as u8), d.and_then(|d| d.level_note.clone()));
            eprintln!(
                "[crash] t={t:.0} shot {:?} time {:.1} stopped {} paints {:?}",
                d.map(|d| d.live.cur),
                d.map_or(0.0, |d| d.live.t),
                app.crash_stopped,
                app.stage_generation().map(|g| g.0)
            );
            run.mark = t;
            if t > 45.0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                run.step = 2;
            }
        }
        _ => {}
    }
}

// The `resize` scenario: the window is made small, large, tall and then dragged through forty
// sizes in a row, while the stage keeps drawing. Reports the longest stall and what the stage
// picture looked like each time.

const SIZES: [(f32, f32); 6] = [(1000.0, 640.0), (1800.0, 1100.0), (520.0, 900.0), (360.0, 360.0), (2400.0, 1300.0), (1280.0, 800.0)];

pub(super) fn resize(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let gap = (t - run.mark_tick).max(0.0);
    run.mark_tick = t;
    let ready = app.session.active().is_some_and(|d| d.live.ready);
    match run.step {
        0 if t > 6.0 && ready => {
            run.mark = t;
            run.step = 1;
        }
        // One size at a time, long enough for the page to follow.
        1 => {
            run.worst_gap = run.worst_gap.max(gap);
            if t > run.mark + 0.4 && run.sub < SIZES.len() && run.edit_idx == run.sub {
                let (w, h) = SIZES[run.sub];
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
                run.edit_idx += 1;
                run.mark = t;
                run.worst_gap = 0.0;
            } else if t > run.mark + 2.0 && run.edit_idx > run.sub {
                let shot = app.capture_stage().map(|(w, h, _)| format!("{w}x{h}")).unwrap_or_else(|| "no picture".into());
                let errs = app.session.active().map_or(0, |d| d.live.errors.len());
                eprintln!(
                    "[resize] {:?} -> stage picture {shot} · longest frame {:.0} ms · page errors {errs} · crashes stopped {}",
                    SIZES[run.sub],
                    run.worst_gap * 1000.0,
                    app.crash_stopped
                );
                run.sub += 1;
                run.mark = t;
                if run.sub >= SIZES.len() {
                    run.step = 2;
                    run.sub = 0;
                }
            }
        }
        // A drag: a new size every frame.
        2 => {
            run.worst_gap = run.worst_gap.max(gap);
            if run.sub < 60 {
                let k = run.sub as f32;
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(900.0 + 12.0 * k, 600.0 + 6.0 * (k % 20.0))));
                run.sub += 1;
                run.mark = t;
            } else if t > run.mark + 3.0 {
                let errs = app.session.active().map_or(0, |d| d.live.errors.len());
                let shot = app.capture_stage().map(|(w, h, _)| format!("{w}x{h}")).unwrap_or_else(|| "no picture".into());
                eprintln!(
                    "[resize] 60-step drag -> stage picture {shot} · longest frame {:.0} ms · page errors {errs} · crashes stopped {}",
                    run.worst_gap * 1000.0,
                    app.crash_stopped
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                run.step = 9;
            }
        }
        _ => {}
    }
}
