use super::{Run, save};
use lythos_ui::{LythosApp, StageKey};
use serde_json::json;

// The `scene` scenario: orbit a shot's camera, move a label, measure the effect of deck speed, and
// add an empty shot after shot 3.

const SLOW: usize = 11;

fn cur_t(app: &LythosApp) -> (usize, f64) {
    app.session.active().map(|d| (d.live.cur, d.live.t)).unwrap_or_default()
}

fn counts(app: &LythosApp) -> (usize, usize) {
    app.session.active().map(|d| (d.live.shots.len(), d.text.as_ref().map_or(0, |t| t.slides.len()))).unwrap_or_default()
}

pub(super) fn scene(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 6.0 => {
            let labels = app.session.active().map(|d| d.live.labels.clone()).unwrap_or_default();
            eprintln!("[scene] labels: {} · first ids {:?}", labels.len(), labels.iter().take(3).map(|l| l.id.clone()).collect::<Vec<_>>());
            eprintln!("[scene] has 0:support: {}", labels.iter().any(|l| l.id == "0:support"));
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 4.0 => {
            app.set_camera_mode(true);
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 2.0 => {
            let r = app.orbit_by(120.0, 20.0);
            eprintln!("[scene] orbit on shot 7: {r:?}");
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 9.0 => {
            let d = app.session.active();
            let key = d.and_then(|d| d.live.shots.get(d.live.cur)).map(|s| s.key.clone()).unwrap_or_default();
            let cam = d.and_then(|d| d.stage.as_ref()).and_then(|s| s.shots.as_ref()).and_then(|m| m.get(&key)).and_then(|o| o.cam.clone());
            eprintln!(
                "[scene] shot {key}: mode {:?}, keys {:?}",
                cam.as_ref().map(|c| c.mode.clone()),
                cam.as_ref().and_then(|c| c.keys.as_ref()).map(|k| k.iter().map(|x| (x.t, x.pos)).collect::<Vec<_>>())
            );
            eprintln!("[scene] live camera: {:?} · errors {:?}", app.scene.cam_state, d.map(|d| d.live.errors.clone()));
            save(app, &run.dir, "scene-orbit.png");
            app.set_camera_mode(false);
            app.run("label.set", json!({ "id": "0:support", "set": { "dx": 40.0 } }));
            let dx = app
                .session
                .active()
                .and_then(|d| d.stage.as_ref())
                .and_then(|s| s.labels.as_ref())
                .and_then(|l| l.get("0:support"))
                .and_then(|o| o.dx);
            eprintln!("[scene] support label dx persisted: {dx:?}");
            app.run(
                "shot.set",
                json!({ "key": app.session.active().and_then(|d| d.live.shots.get(SLOW)).map(|s| s.key.clone()), "set": { "still": true } }),
            );
            run.mark = t;
            run.step = 4;
        }
        // Deck speed: the time shot 12 takes to reach 6 s of its own time, at 100% and at 50%.
        4 if t > run.mark + 6.0 => {
            app.run("nav.goto", json!({ "shot": SLOW - 1, "travel": false }));
            run.mark = t;
            run.step = 5;
        }
        5 if t > run.mark + 3.0 => {
            app.run("nav.goto", json!({ "shot": SLOW, "travel": true }));
            run.mark = t;
            run.sub = 1;
            run.step = 6;
        }
        6 if cur_t(app).0 == SLOW && cur_t(app).1 >= 6.0 => {
            run.edit_idx = ((t - run.mark) * 1000.0) as usize;
            eprintln!("[scene] shot 12 reached 6 s at 100% speed after {:.2} s", t - run.mark);
            app.run("nav.goto", json!({ "shot": SLOW - 1, "travel": false }));
            app.run("scene.speed", json!({ "value": 0.5 }));
            run.mark = t;
            run.step = 7;
        }
        7 if t > run.mark + 4.0 => {
            app.run("nav.goto", json!({ "shot": SLOW, "travel": true }));
            run.mark = t;
            run.step = 8;
        }
        8 if cur_t(app).0 == SLOW && cur_t(app).1 >= 6.0 => {
            let slow = f64::from(t - run.mark);
            let fast = run.edit_idx as f64 / 1000.0;
            eprintln!("[scene] shot 12 reached 6 s at 50% speed after {slow:.2} s · ratio {:.3}", slow / fast);
            app.run("scene.speed", json!({ "value": 1.0 }));
            app.run("nav.goto", json!({ "shot": 2, "travel": false }));
            run.mark = t;
            run.step = 9;
        }
        9 if t > run.mark + 4.0 => {
            eprintln!("[scene] before new shot: shots/slides {:?}", counts(app));
            let r = app.run("shot.new", json!({ "base": "$empty" }));
            eprintln!("[scene] shot.new: {r:?}");
            run.mark = t;
            run.step = 10;
        }
        10 if t > run.mark + 9.0 => {
            eprintln!("[scene] after new shot: shots/slides {:?}", counts(app));
            app.run("nav.goto", json!({ "shot": 3, "travel": true }));
            run.mark = t;
            run.step = 11;
        }
        11 if t > run.mark + 6.0 => {
            eprintln!("[scene] on the new shot: {:?} · errors {:?}", cur_t(app), app.errors);
            save(app, &run.dir, "scene-newshot.png");
            let out = run.dir.join("scene.lys");
            app.run("file.save_as", json!({ "path": out }));
            app.run("camera.reset", json!({ "key": "stSlice" }));
            let left = app
                .session
                .active()
                .and_then(|d| d.stage.as_ref())
                .and_then(|s| s.shots.as_ref())
                .map(|m| m.values().filter(|o| o.cam.is_some()).count());
            eprintln!("[scene] shots with a camera override after Reset to Authored: {left:?}");
            app.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 12;
        }
        _ => {}
    }
}

// The `hide` scenario: a hidden shot is stepped over by Next, and a removed 3D object leaves the stage.

fn cur(app: &LythosApp) -> usize {
    app.session.active().map_or(usize::MAX, |d| d.live.cur)
}

pub(super) fn hide(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 6.0 => {
            let key = app.session.active().and_then(|d| d.live.shots.get(7).map(|s| s.key.clone())).unwrap_or_default();
            app.run("shot.hide", json!({ "key": key }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 4.0 => {
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 3.0 => {
            eprintln!("[hide] at {}", cur(app));
            app.run("nav.next", json!({}));
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 2.0 => {
            app.run("nav.next", json!({}));
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 3.0 => {
            eprintln!("[hide] after next: {}", cur(app));
            app.run("nav.goto", json!({ "shot": 8, "travel": false }));
            run.mark = t;
            run.step = 20;
        }
        20 if t > run.mark + 3.0 => {
            app.run("nav.prev", json!({}));
            run.mark = t;
            run.step = 21;
        }
        21 if t > run.mark + 3.0 => {
            eprintln!("[hide] back from 8: {} (the hidden shot is 7)", cur(app));
            save(app, &run.dir, "counter.png");
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 22;
        }
        22 if t > run.mark + 3.0 => {
            let (groups, show) = app.session.active().map(|d| (d.live.groups.clone(), d.live.shots[6].show.clone())).unwrap_or_default();
            eprintln!("[hide] groups {groups:?} shown {show:?}");
            for g in &show {
                let r = app.run("scene.remove_object", json!({ "name": g }));
                eprintln!("[hide] removed {g}: {r:?}");
            }
            run.mark = t;
            run.step = 5;
        }
        5 if t > run.mark + 4.0 => {
            save(app, &run.dir, "removed.png");
            app.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 6;
        }
        _ => {}
    }
}

// The `present` scenario: F fills the display and nothing can be edited there; Escape returns and
// editing is back.

fn sizes(app: &LythosApp) -> String {
    let d = app.session.active();
    format!(
        "show {} · page {:?} · frame {:?}",
        app.presenting(),
        d.map(|d| app.live_size_now(d)).map(|s| (s.w, s.h)),
        app.capture_stage().map(|(w, h, _)| (w, h))
    )
}

fn title(app: &LythosApp) -> Option<String> {
    app.session.active().and_then(|d| d.text.as_ref()).and_then(|t| t.slides[6].blocks[1].title.clone())
}

pub(super) fn present(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            eprintln!("[present] before: {}", sizes(app));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 4.0 => {
            app.press_stage_key(StageKey::F);
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 5.0 => {
            eprintln!("[present] after F: {}", sizes(app));
            save(app, &run.dir, "present-fullscreen.png");
            let before = title(app);
            let refused = app.run("block.text", json!({ "target": { "slide": 6, "block": 1 }, "html": "Retyped in fullscreen" })).is_none();
            app.begin_edit(6, 1, None);
            eprintln!(
                "[present] fullscreen: edit refused {refused} · text edit started {} · title unchanged {}",
                app.editing.is_some(),
                title(app) == before
            );
            // Navigation still works.
            app.run("nav.goto", json!({ "shot": 7, "travel": false }));
            app.end_show();
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 5.0 => {
            eprintln!("[present] after leaving: {}", sizes(app));
            let ok = app.run("block.text", json!({ "target": { "slide": 6, "block": 1 }, "html": "Edited after leaving" })).is_some();
            eprintln!("[present] editing is back: {ok}");
            app.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 5;
        }
        _ => {}
    }
}

// The `same` scenario: shot 27 in edit mode and in a show, captured at the same time into the
// shot, so the two can be compared.

pub(super) fn same(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": 27, "travel": true }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 14.0 => {
            save(app, &run.dir, "same-edit.png");
            app.start_show_here();
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 4.0 => {
            save(app, &run.dir, "same-show.png");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 3;
        }
        _ => {}
    }
}
