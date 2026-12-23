//! The `jank` scenario: everyday edits on a real deck, each timed for how long the interface
//! stalled (the longest gap between two frames) and how long the stage took to be ready again.

use lythos_ui::LythosApp;
use serde_json::{Value, json};

use super::Run;

struct Step {
    what: &'static str,
    id: &'static str,
    params: Value,
}

fn steps() -> Vec<Step> {
    let s = |what, id, params| Step { what, id, params };
    vec![
        s("type in a block", "block.text", json!({ "target": { "slide": 2, "block": 1 }, "html": "A typed title" })),
        s("type again", "block.text", json!({ "target": { "slide": 2, "block": 1 }, "html": "A typed title, longer" })),
        s("change slide speed", "shot.set", json!({ "set": { "rate": 1.4 } })),
        s("move the camera", "camera.edit", json!({ "op": "fov", "fov": 42 })),
        s("hide a slide", "shot.hide", json!({})),
        s("show it again", "shot.hide", json!({})),
        s("next slide", "nav.next", json!({})),
        s("next slide", "nav.next", json!({})),
        s("go back", "nav.prev", json!({})),
        s("duplicate a slide", "shot.duplicate", json!({})),
        s("undo", "edit.undo", json!({})),
        s("delete a slide", "shot.delete", json!({})),
        s("undo", "edit.undo", json!({})),
        s("move a slide down", "shot.move", json!({ "by": 1 })),
        s("undo", "edit.undo", json!({})),
        s("join with previous", "shot.join", json!({})),
        s("undo", "edit.undo", json!({})),
        s("remove a 3D object", "scene.remove_object", json!({ "name": "__first__" })),
        s("undo", "edit.undo", json!({})),
        s("burst: 8 deletes, 8 undos", "__burst_delete__", json!({})),
        s("burst: 20 next slides", "__burst_next__", json!({})),
        s("burst: 15 quick edits", "__burst_type__", json!({})),
    ]
}

pub fn tick(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let all = steps();
    let ready = app.session.active().is_some_and(|d| d.live.ready);
    let gap = (t - run.mark_tick).max(0.0);
    run.mark_tick = t;
    // `run.sub` is the step, `run.step` the phase: 0 wait for the deck, 1 settle, 2 act, 3 watch.
    match run.step {
        0 if t > 6.0 && ready && app.thumbs.remaining() == 0 => {
            run.mark = t;
            run.step = 1;
        }
        0 if t > 40.0 => {
            eprintln!("[jank] the deck never became ready");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 9;
        }
        1 if t > run.mark + 2.0 => {
            let Some(st) = all.get(run.sub) else {
                eprintln!("[jank] done");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                run.step = 9;
                return;
            };
            let mut params = st.params.clone();
            if params.get("name").and_then(Value::as_str) == Some("__first__") {
                let g = app.session.active().and_then(|d| d.live.shots.get(d.live.cur).and_then(|s| s.show.first().cloned())).unwrap_or_default();
                params = json!({ "name": g });
            }
            run.worst_gap = 0.0;
            run.went_down = None;
            run.listed0 = app.session.active().map_or(0, |d| d.live.listed);
            run.mark = t;
            let r = match st.id {
                "__burst_delete__" => {
                    for _ in 0..8 {
                        app.run("shot.delete", json!({}));
                    }
                    for _ in 0..8 {
                        app.run("edit.undo", json!({}));
                    }
                    Some(json!({}))
                }
                "__burst_next__" => {
                    for _ in 0..20 {
                        app.run("nav.next", json!({}));
                    }
                    Some(json!({}))
                }
                "__burst_type__" => {
                    for i in 0..15 {
                        app.run("block.text", json!({ "target": { "slide": 3, "block": 1 }, "html": format!("fast {i}") }));
                    }
                    Some(json!({}))
                }
                id => app.run(id, params),
            };
            run.note = if r.is_some() { "" } else { " (refused)" }.to_owned();
            run.step = 2;
        }
        2 => {
            // The longest stall while the command ran and the page answered.
            run.worst_gap = run.worst_gap.max(gap);
            let listed = app.session.active().map_or(0, |d| d.live.listed);
            if listed > run.listed0 && run.went_down.is_none() {
                run.went_down = Some(t);
            }
            if run.went_down.is_some() || t > run.mark + 1.5 {
                let st = &all[run.sub];
                let rebuild = run.went_down.map_or(0.0, |d| d - run.mark);
                eprintln!(
                    "[jank] {:<22} longest frame {:>5.0} ms · {}{}",
                    st.what,
                    run.worst_gap * 1000.0,
                    if run.went_down.is_some() { format!("page reloaded, back after {rebuild:.2} s") } else { "no reload".to_owned() },
                    run.note
                );
                run.sub += 1;
                run.mark = t;
                run.step = 1;
            }
        }
        _ => {}
    }
}
