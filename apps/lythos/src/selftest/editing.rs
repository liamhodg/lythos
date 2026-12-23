use super::{Run, save};
use lythos_ui::{LythosApp, StageInput};
use serde_json::json;

// The `align` scenario: left, centre and right on a paragraph must move its text on the page.

fn rect_of(app: &LythosApp, block: usize) -> String {
    app.session
        .active()
        .and_then(|d| {
            d.live
                .rects
                .blocks
                .iter()
                .find(|b| b.index == block)
                .map(|b| format!("({:.0},{:.0} {:.0}x{:.0})", b.rect.x, b.rect.y, b.rect.w, b.rect.h))
        })
        .unwrap_or_else(|| "none".into())
}

const SHOT: usize = 6;

pub(super) fn align(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let block = std::env::var("LYTHOS_ALIGN_BLOCK").ok().and_then(|v| v.parse().ok()).unwrap_or(4usize);
    let steps = ["left", "center", "right"];
    match run.step {
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": SHOT, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
        s @ 1..=3 if t > run.mark + 3.0 => {
            let v = steps[usize::from(s) - 1];
            let r = app.run("format.align", json!({ "target": { "slide": SHOT, "block": block }, "value": v }));
            eprintln!("[align] {v}: {r:?}");
            run.mark = t;
            run.step = s + 10;
        }
        s @ 11..=13 if t > run.mark + 3.0 => {
            let v = steps[usize::from(s) - 11];
            eprintln!("[align] {v}: rect {}", rect_of(app, block));
            save(app, &run.dir, &format!("align-{v}.png"));
            run.mark = t;
            run.step = if s == 13 { 99 } else { s - 10 + 1 };
        }
        99 => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        _ => {}
    }
}

// The `caret` scenario: type in the middle of a title, wait while the thumbnail page refreshes
// (it used to take the keyboard from the live page), and type again. The two characters must
// land next to each other.

pub(super) fn caret(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 3.0 => {
            app.begin_edit(6, 1, Some((200, 190)));
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 1.0 => {
            app.send_stage_input(StageInput::Text("X".into()));
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 3.0 => {
            eprintln!("[caret] thumbnail page open during the pause: {}", app.thumbs_page_open());
            app.send_stage_input(StageInput::Text("Y".into()));
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 1.0 => {
            let html = app.editing.as_ref().map(|e| e.html.clone()).unwrap_or_default();
            eprintln!("[caret] text now: {html:?} · XY together: {}", html.contains("XY"));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 5;
        }
        _ => {}
    }
}

// The `noadvance` scenario: clicks and double clicks reach the page in edit mode, on the stage
// and on the deck's own buttons, and the shot must not change.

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
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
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
            eprintln!("[noadvance] after the clicks: shot {after} ({})", if after == 6 { "did not advance" } else { "ADVANCED" });
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 3;
        }
        _ => {}
    }
}

// The `textbox` scenario: a text box placed freely on a card must get a rectangle from the page
// (so it can be picked, dragged and edited), and so must a block dragged out of the flow.

fn blocks(app: &LythosApp) -> String {
    app.session
        .active()
        .map(|d| {
            d.live
                .rects
                .blocks
                .iter()
                .map(|b| format!("{}@({:.0},{:.0} {:.0}x{:.0})", b.index, b.rect.x, b.rect.y, b.rect.w, b.rect.h))
                .collect::<Vec<_>>()
                .join("  ")
        })
        .unwrap_or_default()
}

pub(super) fn textbox(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 3.0 => {
            eprintln!("[textbox] before: {}", blocks(app));
            let r = app.run("insert.text", json!({ "kind": "text", "free": true }));
            eprintln!("[textbox] inserted: {r:?}");
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 3.0 => {
            eprintln!("[textbox] after insert: {}", blocks(app));
            save(app, &run.dir, "textbox.png");
            // Drag an existing flow block out of the flow: it becomes a free box too.
            app.run("block.box", json!({ "target": { "slide": 6, "block": 4 }, "box": { "x": 55.0, "y": 60.0, "w": 30.0 } }));
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 3.0 => {
            eprintln!("[textbox] after detaching block 4: {}", blocks(app));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 4;
        }
        _ => {}
    }
}
