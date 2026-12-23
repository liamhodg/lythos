//! The `chaos3d` scenario: play the real deck while moving the camera, removing and restoring
//! 3D objects, hiding and freezing slides, jumping about and undoing, all at a pace no one could
//! keep up with. Then freeze a slide and export it. The page must stay alive, report no errors,
//! and the export must show the frozen frame.

use std::cell::Cell;

use lythos_ui::LythosApp;
use serde_json::{Value, json};

use super::Run;

thread_local! {
    static RNG: Cell<u64> = const { Cell::new(0x9E37_79B9_7F4A_7C15) };
    static REFUSED: Cell<u32> = const { Cell::new(0) };
    static RAN: Cell<u32> = const { Cell::new(0) };
    static WORST: Cell<f32> = const { Cell::new(0.0) };
    static LAST_T: Cell<f64> = const { Cell::new(-1.0) };
    static STALLS: Cell<u32> = const { Cell::new(0) };
}

fn rnd(n: usize) -> usize {
    RNG.with(|r| {
        let mut x = r.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        r.set(x);
        (x % n.max(1) as u64) as usize
    })
}

fn go(app: &mut LythosApp, id: &str, p: Value) {
    RAN.with(|c| c.set(c.get() + 1));
    if app.run(id, p).is_none() {
        REFUSED.with(|c| c.set(c.get() + 1));
    }
}

fn chaos(app: &mut LythosApp) {
    let (n, cur, groups, shown) = match app.session.active() {
        Some(d) => (d.live.shots.len(), d.live.cur, d.live.groups.clone(), d.live.shots.get(d.live.cur).map(|s| s.show.clone()).unwrap_or_default()),
        None => return,
    };
    let group = |k: usize| groups.get(k % groups.len().max(1)).cloned().unwrap_or_default();
    match rnd(18) {
        0 => go(app, "nav.goto", json!({ "shot": rnd(n), "travel": true })),
        1 => go(app, "nav.goto", json!({ "shot": rnd(n), "travel": false })),
        2 | 3 => go(app, "nav.next", json!({})),
        4 => go(app, "nav.prev", json!({})),
        5 => go(app, "camera.edit", json!({ "op": "orbit", "dx": rnd(200) as f64 - 100.0, "dy": rnd(100) as f64 - 50.0 })),
        6 => go(app, "camera.edit", json!({ "op": "dolly", "delta": rnd(40) as f64 - 20.0 })),
        7 => go(app, "scene.remove_object", json!({ "name": shown.get(rnd(shown.len().max(1))).cloned().unwrap_or_else(|| group(rnd(99))) })),
        8 => go(app, "scene.remove_object", json!({ "name": group(rnd(99)) })),
        9 => go(app, "scene.restore_object", json!({ "name": group(rnd(99)) })),
        10 => go(app, "shot.set", json!({ "set": { "show": [group(rnd(99)), group(rnd(99))] } })),
        11 => go(app, "shot.hide", json!({})),
        12 => {
            let t = app.session.active().map_or(0.0, |d| d.live.t);
            go(app, "shot.set", json!({ "set": { "tOff": t, "tMax": t } }));
        }
        13 => go(app, "shot.set", json!({ "unset": ["tOff", "tMax"] })),
        14 | 15 => go(app, "edit.undo", json!({})),
        16 => go(app, "edit.redo", json!({})),
        _ => go(app, "shot.set", json!({ "set": { "rate": 0.2 + rnd(30) as f64 / 10.0 } })),
    }
    let _ = cur;
}

pub fn tick(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let gap = (t - run.mark_tick).max(0.0);
    run.mark_tick = t;
    let ready = app.session.active().is_some_and(|d| d.live.ready);
    match run.step {
        0 if t > 6.0 && ready && app.thumbs.remaining() == 0 => {
            run.mark = t;
            run.step = 1;
            let d = app.session.active();
            eprintln!("[chaos3d] start: {} shots, {} groups", d.map_or(0, |d| d.live.shots.len()), d.map_or(0, |d| d.live.groups.len()));
        }
        0 if t > 40.0 => {
            eprintln!("[chaos3d] the deck never became ready");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 99;
        }
        // Phase 1: one random action every ~0.12 s for 45 s, with the stage playing throughout.
        1 => {
            if gap > WORST.with(Cell::get) {
                WORST.with(|w| w.set(gap));
            }
            if t > run.mark + 0.12 {
                run.mark = t;
                chaos(app);
                run.frames += 1;
            }
            // Is the clock moving on the page?
            if let Some(d) = app.session.active().filter(|d| d.live.ready) {
                let now = d.live.t;
                if (now - LAST_T.with(Cell::get)).abs() < 1e-9 && run.frames % 40 == 39 {
                    STALLS.with(|c| c.set(c.get() + 1));
                }
                LAST_T.with(|l| l.set(now));
            }
            if t > 51.0 {
                let d = app.session.active();
                eprintln!(
                    "[chaos3d] {} actions ({} refused) · longest frame {:.0} ms · errors {:?} · ready {}",
                    RAN.with(Cell::get),
                    REFUSED.with(Cell::get),
                    WORST.with(Cell::get) * 1000.0,
                    d.map(|d| d.live.errors.clone()).unwrap_or_default(),
                    d.is_some_and(|d| d.live.ready)
                );
                // Undo everything, then check the deck is as it began.
                let mut n = 0;
                while app.run("edit.undo", json!({})).is_some() && n < 1000 {
                    n += 1;
                }
                eprintln!("[chaos3d] undid {n} steps");
                run.mark = t;
                run.step = 2;
            }
        }
        2 if t > run.mark + 1.0 && (t * 2.0) as u32 != run.frames as u32 => {
            run.frames = (t * 2.0) as u32 as u64;
            if let Some(d) = app.session.active() {
                eprintln!(
                    "[chaos3d] t={t:.1} cur {} shot-t {:.2} ready {} listed {} errors {}",
                    d.live.cur,
                    d.live.t,
                    d.live.ready,
                    d.live.listed,
                    d.live.errors.len()
                );
            }
            if t > run.mark + 6.0 {
                run.step = 20;
            }
        }
        20 => {
            let d = app.session.active();
            eprintln!(
                "[chaos3d] after undo: ready {} · errors {:?} · dirty {} · shots {}",
                d.is_some_and(|d| d.live.ready),
                d.map(|d| d.live.errors.clone()).unwrap_or_default(),
                d.is_some_and(|d| d.is_dirty()),
                d.map_or(0, |d| d.live.shots.len())
            );
            super::save(app, &run.dir, "chaos-after-undo.png");
            // Freeze shot 6 at a moment that is not its poster, and look at it live.
            let r = app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            eprintln!("[chaos3d] goto 6 -> {r:?}");
            run.mark = t;
            run.step = 3;
        }
        3 if t < run.mark + 4.0 => {
            if (t * 4.0) as u32 != run.frames as u32 {
                run.frames = (t * 4.0) as u32 as u64;
                if let Some(d) = app.session.active() {
                    eprintln!("[chaos3d] +{:.2}s cur {} t {:.2} ready {} listed {}", t - run.mark, d.live.cur, d.live.t, d.live.ready, d.live.listed);
                }
            }
        }
        3 => {
            let d = app.session.active();
            eprintln!("[chaos3d] before freeze: cur {:?} t {:?}", d.map(|d| d.live.cur), d.map(|d| d.live.t));
            let r = app.run("shot.set", json!({ "set": { "tOff": 1.0, "tMax": 1.0 } }));
            eprintln!("[chaos3d] freeze -> {r:?}");
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 5.0 => {
            let d = app.session.active();
            eprintln!("[chaos3d] frozen live: cur {:?} t {:?}", d.map(|d| d.live.cur), d.map(|d| d.live.t));
            super::save(app, &run.dir, "frozen-live.png");
            app.ui.export.kind = 1;
            app.ui.export.range = 2;
            app.ui.export.moment = 0;
            app.ui.export.resolution = 0;
            let out = run.dir.join("frozen-poster.png");
            app.ui.export.kind = 1;
            app.start_export_to(out);
            run.mark = t;
            run.step = 5;
        }
        5 if !app.export_busy() && t > run.mark + 2.0 => {
            eprintln!("[chaos3d] export (poster moment): {}", app.export_status().unwrap_or_default());
            app.ui.export.moment = 1;
            app.start_export_to(run.dir.join("frozen-end.png"));
            run.mark = t;
            run.step = 6;
        }
        6 if !app.export_busy() && t > run.mark + 2.0 => {
            eprintln!("[chaos3d] export (end moment): {}", app.export_status().unwrap_or_default());
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            app.quit_confirmed = true;
            run.step = 99;
        }
        _ => {}
    }
}
