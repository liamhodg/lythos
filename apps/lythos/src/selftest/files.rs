use super::{Run, save};
use lythos_engine::Session;
use lythos_ui::{LythosApp, StageInput};
use serde_json::json;

// The `finder` scenario: report the open decks every two seconds, so a test can open a deck
// from outside (`open -a`) and see it arrive.

pub(super) fn finder(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    if t > run.mark + 2.0 {
        run.mark = t;
        let names: Vec<String> = app.session.documents().iter().map(|d| d.title()).collect();
        eprintln!("[finder] t={t:.0} open decks: {names:?}");
        if t > 30.0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

// The `newdeck` scenario: File > New opens the blank studio, the stage plays it, and the
// scene commands work on it (a new shot, a 3D label, a card of text).

fn state(app: &LythosApp) -> String {
    app.session
        .active()
        .map(|d| {
            format!(
                "shots {} · level {} · errors {:?} · cards {:?}",
                d.live.shots.len(),
                d.level as u8,
                d.live.errors,
                d.text.as_ref().map(|t| t.slides.len())
            )
        })
        .unwrap_or_default()
}

pub(super) fn newdeck(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if t > 6.0 => {
            let r = app.run("file.new", json!({ "template": "blank" }));
            eprintln!("[newdeck] new: {:?}", r.map(|v| v["title"].clone()));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 5.0 => {
            eprintln!("[newdeck] after open: {}", state(app));
            app.run("shot.new", json!({ "base": "$empty" }));
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 5.0 => {
            eprintln!("[newdeck] after New Shot: {}", state(app));
            app.run("insert.text", json!({ "kind": "text" }));
            let g = app.session.active().and_then(|d| d.live.groups.first().cloned());
            eprintln!("[newdeck] groups: {g:?}");
            if let Some(g) = g {
                let r = app.run("label.add", json!({ "text": "A label in the studio", "group": g, "local": [0.0, 10.0, 0.0], "on": ["intro"] }));
                eprintln!("[newdeck] label.add: {:?}", r.is_some());
            }
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 5.0 => {
            eprintln!("[newdeck] after text + label: {}", state(app));
            app.run("nav.goto", json!({ "shot": 0, "travel": false }));
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 4.0 => {
            save(app, &run.dir, "newdeck.png");
            eprintln!("[newdeck] final: {} · labels {}", state(app), app.session.active().map_or(0, |d| d.live.labels.len()));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 5;
        }
        _ => {}
    }
}

// The `savecheck` scenario: type into a title on the live page, save while the edit is still
// open, and read the file back from disk with a fresh session.

pub(super) fn savecheck(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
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
            app.send_stage_message(&json!({ "op": "edit.selectAll" }));
            run.mark = t;
            run.step = 3;
        }
        // Chromium handles the script message asynchronously, ahead of the next keystroke.
        3 if t > run.mark + 0.3 => {
            app.send_stage_input(StageInput::Text("Typed, then saved while editing".into()));
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 1.0 => {
            if !app.request_save(false) {
                eprintln!("[savecheck] did not start: {:?}", app.save_error);
                app.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            run.step = 5;
        }
        5 if !app.session.saves_pending() => {
            let path = app.session.active().and_then(|d| d.path.clone()).unwrap_or_default();
            let saved = app.save_error.is_none();
            eprintln!(
                "[savecheck] saved: {saved} · editing still open: {} · dirty after: {}",
                app.editing.is_some(),
                app.session.active().is_some_and(|d| d.is_dirty())
            );
            let mut s = Session::new();
            let r = s.execute("file.open", &json!({ "path": path }));
            let title = s.doc().ok().and_then(|d| d.text.as_ref()?.slides[6].blocks[1].title.clone());
            eprintln!("[savecheck] reopened: {:?} · title {:?}", r.map(|_| "ok"), title);
            let strays: Vec<String> = std::fs::read_dir(std::path::Path::new(&path).parent().unwrap_or_else(|| std::path::Path::new(".")))
                .map(|d| {
                    d.filter_map(Result::ok)
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .filter(|n| n.contains("saving") || n.ends_with(".tmp"))
                        .collect()
                })
                .unwrap_or_default();
            eprintln!("[savecheck] stray temp files: {strays:?}");
            app.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 6;
        }
        _ => {}
    }
}

// The `thumbsave` scenario: wait for the thumbnails, save the deck with them to
// `LYTHOS_THUMB_OUT`, and report how many were already there at the start (stored in the deck).

pub(super) fn thumbsave(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 if !app.thumbs.images.is_empty() => {
            eprintln!(
                "[thumbs] at start: {} of {} shown, thumbnail page open: {}",
                app.thumbs.done(),
                app.thumbs.images.len(),
                app.thumbs.page.is_some()
            );
            run.mark = t;
            run.step = 1;
        }
        1 if app.thumbs.remaining() == 0 && app.thumbs.page.is_none() || t > run.mark + 40.0 => {
            eprintln!(
                "[thumbs] settled after {:.1} s: {} of {} · page open: {}",
                t - run.mark,
                app.thumbs.done(),
                app.thumbs.images.len(),
                app.thumbs.page.is_some()
            );
            if let Some(out) = std::env::var_os("LYTHOS_THUMB_OUT") {
                let r = app.run("file.save_as", json!({ "path": out.to_string_lossy() }));
                eprintln!("[thumbs] saved: {r:?}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 2;
        }
        _ => {}
    }
}
