use super::{Run, save};
use lythos_ui::{LythosApp, StageInput};
use serde_json::json;

const SHOT: usize = 6;

// Continuations share the preceding card, so shot and slide indices can differ.
fn start(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let Some(shot) = app.session.active().and_then(|d| d.live.shots.get(SHOT)) else {
        eprintln!("[selftest] cannot find shot {SHOT}");
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        return;
    };
    run.edit_idx = shot.card;
    app.run("nav.goto", json!({ "shot": SHOT, "travel": false }));
    run.mark = t;
    run.step = 1;
}

fn rect_of(app: &LythosApp, slide: usize, block: usize) -> String {
    app.session
        .active()
        .and_then(|d| d.live.rects.block(slide, block))
        .map(|b| format!("({:.0},{:.0} {:.0}x{:.0})", b.rect.x, b.rect.y, b.rect.w, b.rect.h))
        .unwrap_or_else(|| "none".into())
}

pub(super) fn align(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let block = std::env::var("LYTHOS_ALIGN_BLOCK").ok().and_then(|v| v.parse().ok()).unwrap_or(4usize);
    let steps = ["left", "center", "right"];
    match run.step {
        0 if t > 6.0 => start(app, run, t, ctx),
        s @ 1..=3 if t > run.mark + 3.0 => {
            let v = steps[usize::from(s) - 1];
            let slide = run.edit_idx;
            let r = app.run("format.align", json!({ "target": { "slide": slide, "block": block }, "value": v }));
            eprintln!("[align] {v}: {r:?}");
            run.mark = t;
            run.step = s + 10;
        }
        s @ 11..=13 if t > run.mark + 3.0 => {
            let v = steps[usize::from(s) - 11];
            eprintln!("[align] {v}: rect {}", rect_of(app, run.edit_idx, block));
            save(app, &run.dir, &format!("align-{v}.png"));
            run.mark = t;
            run.step = if s == 13 { 99 } else { s - 10 + 1 };
        }
        99 => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        _ => {}
    }
}

pub(super) fn caret(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 6.0 => start(app, run, t, ctx),
        1 if t > run.mark + 3.0 => {
            app.begin_edit(run.edit_idx, 1, Some((200, 190)));
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 1.0 => {
            app.send_stage_input(StageInput::Text("X".into()));
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 3.0 => {
            eprintln!("[caret] thumbnail page open during the pause: {}", app.thumbs.page.is_some());
            app.send_stage_input(StageInput::Text("Y".into()));
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 1.0 => {
            let html = app.edit.active.as_ref().map(|e| e.html.clone()).unwrap_or_default();
            eprintln!("[caret] text now: {html:?} · XY together: {}", html.contains("XY"));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 5;
        }
        _ => {}
    }
}

fn click(app: &mut LythosApp, x: i32, y: i32, clicks: u8) {
    app.send_stage_input(StageInput::Focus(true));
    for n in 1..=clicks {
        app.send_stage_input(StageInput::PointerButton { x, y, down: true, clicks: n });
        app.send_stage_input(StageInput::PointerButton { x, y, down: false, clicks: n });
    }
}

pub(super) fn noadvance(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let cur = |app: &LythosApp| app.session.active().map_or(usize::MAX, |d| d.live.cur);
    match run.step {
        0 if t > 6.0 => start(app, run, t, ctx),
        1 if t > run.mark + 3.0 => {
            eprintln!("[noadvance] on shot {}", cur(app));
            // Empty stage, the title, and the page's own next and fullscreen buttons.
            for (x, y, n) in [(1200, 700, 1), (1200, 700, 2), (300, 200, 2), (1500, 50, 1), (1430, 50, 1)] {
                click(app, x, y, n);
            }
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 3.0 => {
            let after = cur(app);
            eprintln!(
                "[noadvance] after the clicks: shot {after} ({})",
                if after == SHOT { "did not advance" } else { "ADVANCED" }
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 3;
        }
        _ => {}
    }
}

fn blocks(app: &LythosApp, slide: usize) -> String {
    app.session
        .active()
        .map(|d| {
            d.live
                .rects
                .blocks_for_slide(slide)
                .iter()
                .map(|b| format!("{}@({:.0},{:.0} {:.0}x{:.0})", b.index, b.rect.x, b.rect.y, b.rect.w, b.rect.h))
                .collect::<Vec<_>>()
                .join("  ")
        })
        .unwrap_or_default()
}

pub(super) fn textbox(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 6.0 => start(app, run, t, ctx),
        1 if t > run.mark + 3.0 => {
            eprintln!("[textbox] before: {}", blocks(app, run.edit_idx));
            let r = app.run("insert.text", json!({ "kind": "text", "free": true }));
            eprintln!("[textbox] inserted: {r:?}");
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 3.0 => {
            eprintln!("[textbox] after insert: {}", blocks(app, run.edit_idx));
            save(app, &run.dir, "textbox.png");
            let slide = run.edit_idx;
            app.run(
                "block.box",
                json!({ "target": { "slide": slide, "block": 4 }, "box": { "x": 55.0, "y": 60.0, "w": 30.0 } }),
            );
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 3.0 => {
            eprintln!("[textbox] after detaching block 4: {}", blocks(app, run.edit_idx));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 4;
        }
        _ => {}
    }
}
