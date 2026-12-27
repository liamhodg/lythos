//! Repeatable timings through the actual editor and stage. The host observes
//! new frame generations and render replies, not physical display scan-out.
use super::{Run, jank::distribution};
use lythos_ui::{LythosApp, equation::Status};
use serde_json::json;
use std::time::Instant;

const FORMULA: &str = "m(z)=\\frac{1}{n}\\operatorname{tr}(A-zI)^{-1}";

#[derive(Default)]
pub(super) struct Samples {
    frame: Vec<f32>,
    paint: Vec<f32>,
    equation: Vec<f32>,
    save_call: Vec<f32>,
    save_receipt: Vec<f32>,
    save_started: Option<Instant>,
    generation: Option<u64>,
    repeated_ticks: usize,
    skipped_generations: u64,
    last_paint: Option<f32>,
    shot_time: f64,
    last_play: f32,
}

impl Samples {
    fn write(&self, dir: &std::path::Path) -> std::io::Result<()> {
        let mut raw = serde_json::Map::new();
        let mut summary = serde_json::Map::new();
        for (name, values) in [
            ("frame", &self.frame),
            ("paint", &self.paint),
            ("equation", &self.equation),
            ("save_call", &self.save_call),
            ("save_receipt", &self.save_receipt),
        ] {
            summary.insert(name.into(), distribution(values));
            raw.insert(name.into(), json!(values));
        }
        let report = json!({
            "summary":summary,"samples_ms":raw,"shot_time":self.shot_time,
            "repeated_ticks":self.repeated_ticks,"skipped_generations":self.skipped_generations,
            "save_receipt_clock":"request_to_clean",
        });
        std::fs::write(dir.join("interactive.json"), serde_json::to_vec_pretty(&report)?)
    }
}

fn finish(app: &mut LythosApp, run: &mut Run, ctx: &egui::Context, reason: &str) {
    eprintln!("[interactive] {reason}");
    run.step = 9;
    app.quit_confirmed = true;
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
}

pub(super) fn tick(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    if run.step == 9 {
        return;
    }
    if t > 90. {
        return finish(app, run, ctx, "timed out");
    }
    let Some(doc) = app.session.active() else { return };
    let s = &mut run.samples;
    match run.step {
        0 if t > 6. && doc.live.ready && app.thumbs.remaining() == 0 => {
            // On this deck, travelling to shot 12 stops after 0.3 s for a
            // keypress. Jump directly to start its continuous camera motion.
            app.run("nav.goto", json!({"shot": 11, "travel": false}));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 1. && doc.live.cur == 11 && doc.live.phase == 2 => {
            s.shot_time = doc.live.t;
            s.last_play = t;
            app.set_playing(true);
            run.mark = t;
            run.mark_tick = t;
            run.step = 2;
        }
        2 => {
            s.frame.push((t - run.mark_tick) * 1000.);
            run.mark_tick = t;
            if let Some((generation, width, height)) = app.stage_generation() {
                if s.generation == Some(generation) {
                    s.repeated_ticks += 1;
                } else {
                    if let Some(previous) = s.generation {
                        s.skipped_generations += generation.saturating_sub(previous).saturating_sub(1);
                    }
                    if let Some(last) = s.last_paint.replace(t) {
                        s.paint.push((t - last) * 1000.);
                    } else {
                        eprintln!("[interactive] stage {width}x{height}");
                    }
                    s.generation = Some(generation);
                }
            }
            if doc.live.cur != 11 || doc.live.phase != 2 {
                return finish(app, run, ctx, "shot no longer playing");
            }
            // macOS may leave a scripted window in the background. Renew
            // Play without seeking to give both builds the foreground cadence.
            if app.idle_repaint().as_millis() > 100 {
                return finish(app, run, ctx, "playback was throttled");
            }
            if t > run.mark + 4. {
                s.shot_time = doc.live.t - s.shot_time;
                app.run("nav.goto", json!({"shot": 6, "travel": false}));
                run.mark = t;
                run.step = 3;
            } else if t - s.last_play >= 1. {
                app.set_playing(true);
                s.last_play = t;
            }
        }
        3 if t > run.mark + 1. => {
            app.insert_equation();
            run.mark = t;
            run.step = 4;
        }
        4 if run.sub > 0 || t > run.mark + 1. => {
            let Some(l) = app.eq.latex.as_mut().filter(|l| l.settled()) else { return };
            if run.sub > 0 {
                s.equation.push((t - run.mark) * 1000.);
            }
            if run.sub < FORMULA.len() {
                run.sub += 1;
                l.source = FORMULA[..run.sub].to_owned();
            } else {
                if !matches!(l.status, Status::Ok { .. }) {
                    return finish(app, run, ctx, "final equation rejected");
                }
                app.close_latex();
                // All repeated saves target a new file inside the scenario directory.
                let destination = run.dir.join("measure.lys");
                if destination.exists() || app.run("file.save_as", json!({"path":destination})).is_none() {
                    return finish(app, run, ctx, "could not create test copy");
                }
                run.step = 5;
            }
            run.mark = t;
        }
        5 if t > run.mark + 0.15 => {
            let edit = json!({"target":{"slide":6,"block":1},"html":format!("Sample {}",s.save_call.len())});
            if app.run("block.text", edit).is_none() {
                return finish(app, run, ctx, "edit refused");
            }
            let now = Instant::now();
            if !app.request_save(false) {
                return finish(app, run, ctx, "save refused");
            }
            let elapsed = now.elapsed().as_secs_f32() * 1000.;
            s.save_call.push(elapsed);
            // A synchronous baseline is already clean on return. Charging it
            // for the next browser pump hides the cost of asynchronous pickup.
            if app.session.active().is_some_and(|d| !d.is_dirty()) {
                s.save_receipt.push(elapsed);
            } else {
                s.save_started = Some(now);
            }
            run.mark = t;
            run.step = 6;
        }
        6 if !doc.is_dirty() => {
            if let Some(start) = s.save_started.take() {
                s.save_receipt.push(start.elapsed().as_secs_f32() * 1000.);
            }
            if s.save_call.len() == 12 {
                let result = s.write(&run.dir);
                finish(app, run, ctx, if result.is_ok() { "done" } else { "could not write report" });
            } else {
                run.step = 5;
            }
        }
        _ => {}
    }
}
