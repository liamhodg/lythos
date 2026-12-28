use lythos_ui::LythosApp;
use serde_json::{Value, json};

use super::Run;

// A fresh paint is observable from the host. It may still contain an animation
// from before the command, so report this separately from a confirmed reload.
#[derive(Default)]
pub(super) struct Timings {
    generation: Option<u64>,
    frames_ms: Vec<f32>,
    paint_ms: Vec<f32>,
    reload_ms: Vec<f32>,
    actions: Vec<Value>,
}

pub(super) fn distribution(samples: &[f32]) -> Value {
    let mut values = samples.to_vec();
    values.sort_by(f32::total_cmp);
    let n = values.len();
    let percentile = |p: usize| values.get((n * p).div_ceil(100).saturating_sub(1));
    json!({"samples":n,"median_ms":percentile(50),"p95_ms":percentile(95),"max_ms":values.last()})
}

impl Timings {
    fn report(&self, dir: &std::path::Path) -> std::io::Result<()> {
        let summary = json!({"frame":distribution(&self.frames_ms),"next_paint":distribution(&self.paint_ms),
            "reload":distribution(&self.reload_ms)});
        eprintln!("[jank] {summary}");
        let report = json!({"summary":summary,"actions":self.actions,"frame_ms":self.frames_ms,"next_paint_ms":self.paint_ms,"reload_ms":self.reload_ms});
        std::fs::write(dir.join("jank.json"), serde_json::to_vec_pretty(&report)?)
    }
}

struct Step {
    what: &'static str,
    id: &'static str,
    params: Value,
}

fn steps() -> Vec<Step> {
    let s = |what, id, params| Step { what, id, params };
    vec![
        s(
            "type in a block",
            "block.text",
            json!({ "target": { "slide": 2, "block": 1 }, "html": "A typed title" }),
        ),
        s(
            "type again",
            "block.text",
            json!({ "target": { "slide": 2, "block": 1 }, "html": "A typed title, longer" }),
        ),
        s("change slide speed", "shot.set", json!({ "set": { "rate": 1.4 } })),
        s(
            "move the camera",
            "camera.edit",
            json!({ "op": "fov", "fov": 42, "authored":{"samples":[{"t":0,"pos":[0,10,40],"target":[0,0,0]}]} }),
        ),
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
                match run.timings.report(&run.dir) {
                    Ok(()) => eprintln!("[jank] done"),
                    Err(error) => eprintln!("[jank] cannot write measurements: {error}"),
                }
                app.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                run.step = 9;
                return;
            };
            let mut params = st.params.clone();
            if params.get("name").and_then(Value::as_str) == Some("__first__") {
                let g = app
                    .session
                    .active()
                    .and_then(|d| d.live.shots.get(d.live.cur).and_then(|s| s.show.first().cloned()))
                    .unwrap_or_default();
                params = json!({ "name": g });
            }
            run.timings.generation = app.stage_generation().map(|g| g.0);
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
                        app.run(
                            "block.text",
                            json!({ "target": { "slide": 3, "block": 1 }, "html": format!("fast {i}") }),
                        );
                    }
                    Some(json!({}))
                }
                id => app.run(id, params),
            };
            run.note = if r.is_some() { "" } else { " (refused)" }.to_owned();
            run.step = 2;
        }
        2 => {
            run.worst_gap = run.worst_gap.max(gap);
            run.timings.frames_ms.push(gap * 1000.);
            if let (Some(before), Some((after, _, _))) = (run.timings.generation, app.stage_generation())
                && before != after
                && run.note.is_empty()
            {
                run.timings.paint_ms.push((t - run.mark) * 1000.);
                run.timings.generation = None;
            }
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
                    if run.went_down.is_some() {
                        format!("page reloaded, back after {rebuild:.2} s")
                    } else {
                        "no reload".to_owned()
                    },
                    run.note
                );
                if run.went_down.is_some() {
                    run.timings.reload_ms.push(rebuild * 1000.);
                }
                run.timings.actions.push(json!({"action":st.what,"command":st.id,"accepted":run.note.is_empty(),"max_frame_ms":run.worst_gap*1000.}));
                run.sub += 1;
                run.mark = t;
                run.step = 1;
            }
        }
        _ => {}
    }
}
