//! Set `LYTHOS_SELFTEST` to the output directory and `LYTHOS_SELFTEST_MODE` to the scenario.

use std::path::{Path, PathBuf};

mod chaos3d;
mod editing;
mod equations;
mod export;
mod files;
mod playback;
mod rendering;

mod chat;
mod interactive;
mod jank;
mod script;

use lythos_ui::{LythosApp, StageKey};
use serde_json::json;

#[derive(Default)]
pub struct Run {
    pub dir: PathBuf,
    pub frames: u64,
    pub step: u8,
    pub sub: usize,
    pub edit_idx: usize,
    pub mark: f32,
    pub mark_tick: f32,
    pub worst_gap: f32,
    pub went_down: Option<f32>,
    pub note: String,
    pub listed0: u64,
    reported_transport: bool,
    timings: jank::Timings,
    samples: interactive::Samples,
}

impl Run {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, ..Default::default() }
    }
}

pub(crate) fn save(app: &LythosApp, dir: &Path, name: &str) {
    match app.capture_stage() {
        Some((w, h, bgra)) => {
            let mut rgba = Vec::with_capacity(bgra.len());
            for px in bgra.as_chunks::<4>().0 {
                rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
            let path = dir.join(name);
            let Ok(file) = std::fs::File::create(&path) else {
                return eprintln!("[selftest] cannot create {}", path.display());
            };
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            match enc.write_header().and_then(|mut wr| wr.write_image_data(&rgba)) {
                Ok(()) => eprintln!("[selftest] wrote {} ({w}x{h})", path.display()),
                Err(e) => eprintln!("[selftest] png: {e}"),
            }
        }
        None => eprintln!("[selftest] no stage frame yet for {name}"),
    }
}

pub fn tick(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    if !run.reported_transport
        && let Some(path) = app.stage_frame_transport()
    {
        eprintln!("[selftest] frame transport {path}");
        run.reported_transport = true;
    }
    match std::env::var("LYTHOS_SELFTEST_MODE").as_deref() {
        Ok("plain") => plain(app, run, t, ctx),
        Ok("roundtrip") => roundtrip(app, run, t, ctx),
        Ok("equations") => equations::equations(app, run, t, ctx),
        Ok("scene") => playback::scene(app, run, t, ctx),
        Ok("present") => playback::present(app, run, t, ctx),
        Ok("thumbsave") => files::thumbsave(app, run, t, ctx),
        Ok("textbox") => editing::textbox(app, run, t, ctx),
        Ok("savecheck") => files::savecheck(app, run, t, ctx),
        Ok("finder") => files::finder(app, run, t, ctx),
        Ok("caret") => editing::caret(app, run, t, ctx),
        Ok("frames") => rendering::frames(app, run, t, ctx),
        Ok("hide") => playback::hide(app, run, t, ctx),
        Ok("script") => script::tick(app, run, t, ctx),
        Ok("chat") => chat::tick(app, run, t, ctx),
        Ok("blank") => export::blank(app, run, t, ctx),
        Ok("freezex") => export::freezex(app, run, t, ctx),
        Ok("chaos3d") => chaos3d::tick(app, run, t, ctx),
        Ok("interactive") => interactive::tick(app, run, t, ctx),
        Ok("jank") => jank::tick(app, run, t, ctx),
        Ok("resize") => rendering::resize(app, run, t, ctx),
        Ok("align") => editing::align(app, run, t, ctx),
        Ok("same") => playback::same(app, run, t, ctx),
        Ok("crash") => rendering::crash(app, run, t, ctx),
        Ok("newdeck") => files::newdeck(app, run, t, ctx),
        Ok("noadvance") => editing::noadvance(app, run, t, ctx),
        Ok("convert") => equations::convert(app, run, t, ctx),
        Ok("export") => export::export_all(app, run, t, ctx),
        // The external harness terminates only its own child after each checkpoint.
        Ok("recovery_a") => {
            if run.step == 0
                && t > 1.0
                && app.run("archive.add", json!({"member":"notes/unsaved.txt","base64":"aGk="})).is_some()
            {
                run.step = 1;
            }
            if run.step == 1
                && app
                    .session
                    .active()
                    .is_some_and(|d| app.session.recovery.status(d.uid).and_then(|s| s.last_success).is_some())
            {
                eprintln!("[recovery] verified backup");
                run.step = 2;
            }
        }
        Ok(mode @ ("recovery_b" | "recovery_c")) if run.step == 0 => {
            let Some(e) = app.docs.recovery_offer.first().cloned() else {
                return;
            };
            if app.run("file.recover", json!({ "file": e.file, "original": e.original })).is_none() {
                return;
            }
            app.docs.recovery_offer.remove(0);
            let verified = |s: &lythos_engine::Session| {
                s.active()
                    .and_then(|d| d.archive().get("notes/unsaved.txt"))
                    .is_some_and(|e| e.bytes.as_ref() == b"hi")
            };
            if !verified(&app.session) || !app.session.active().is_some_and(|d| d.is_dirty()) {
                return;
            }
            run.step = 1;
            if mode == "recovery_b" {
                eprintln!("[recovery] adopted unsaved edit");
            } else {
                let path = run.dir.join("recovered.lys");
                let mut re = lythos_engine::Session::new();
                if app.run("file.save_as", json!({"path":path})).is_some()
                    && re.execute("file.open", &json!({"path":path})).is_ok()
                    && verified(&re)
                    && app
                        .session
                        .recovery
                        .dir
                        .as_deref()
                        .is_some_and(|dir| lythos_engine::recovery::list(dir).is_empty())
                {
                    eprintln!("[recovery] verified saved edit");
                }
                app.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        Ok("recovery_b" | "recovery_c") => {}
        Ok("edit") => edit(app, run, t, ctx),
        Ok("boxes") => match run.step {
            0..=2 => boxes_picture(app, run, t),
            3..=7 => boxes_insert(app, run, t),
            _ => boxes_drag(app, run, t, ctx),
        },
        _ => default(app, run, t, ctx),
    }
}

fn default(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let report = |app: &LythosApp, what: &str| {
        if let Some(d) = app.session.active() {
            eprintln!(
                "[selftest] {what}: shot {} of {} · errors {:?}",
                d.live.cur,
                d.live.shots.len(),
                d.live.errors
            );
        }
    };
    match run.step {
        0 if t > 5.0 => {
            save(app, &run.dir, "shot-a.png");
            report(app, "after open");
            run.step = 1;
        }
        1 if t > 25.0 || (!app.thumbs.is_empty() && app.thumbs.remaining() == 0 && app.thumbs.page.is_none()) => {
            eprintln!(
                "[selftest] thumbnails: {} of {} in {:?}, skipped {:?}",
                app.thumbs.done(),
                app.thumbs.len(),
                app.thumbs.finished_after,
                app.thumbs.skipped
            );
            eprintln!("[selftest] thumbnail size: {:?}", app.thumbs.texture(0).map(|t| t.size()));
            for i in 26..=29 {
                if let Some(img) = app.thumbs.raw(i) {
                    let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    if let Ok(f) = std::fs::File::create(run.dir.join(format!("thumb-{i}.png"))) {
                        let mut enc =
                            png::Encoder::new(std::io::BufWriter::new(f), img.size[0] as u32, img.size[1] as u32);
                        enc.set_color(png::ColorType::Rgba);
                        enc.set_depth(png::BitDepth::Eight);
                        let _ = enc.write_header().and_then(|mut w| w.write_image_data(&rgba));
                    }
                }
            }
            app.run("nav.goto", json!({ "shot": 11, "travel": true }));
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 5.0 => {
            report(app, "after nav.goto 11 (thumbnail 12)");
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 4.0 => {
            report(app, "slide 7 (shot 6)");
            if let Some(d) = app.session.active() {
                eprintln!("[selftest] card rect: {:?}", d.live.rects.card);
                for b in d.live.rects.card_blocks().map_or(&[][..], |(_, blocks)| blocks) {
                    eprintln!(
                        "[selftest] block {}: x {:.1} y {:.1} w {:.1} h {:.1}",
                        b.index, b.rect.x, b.rect.y, b.rect.w, b.rect.h
                    );
                }
            }
            app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 2 }] }));
            save(app, &run.dir, "shot-b.png");
            app.run("select.clear", json!({}));
            app.press_stage_key(StageKey::Right);
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 3.0 => {
            report(app, "after Right from shot 6");
            eprintln!("[selftest] errors: {:?}", app.errors);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 5;
        }
        _ => {}
    }
}

fn plain(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    if run.step == 0 && t > 9.0 {
        save(app, &run.dir, "plain.png");
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        run.step = 1;
    }
}

fn roundtrip(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let live = |app: &LythosApp| {
        app.session.active().map(|d| (d.live.cur, d.live.shots.len(), d.live.errors.clone())).unwrap_or_default()
    };
    let title =
        |app: &LythosApp| app.session.active().and_then(|d| d.live.rects.block(6, 1).map(|b| (b.rect, b.font_px)));
    match run.step {
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 4.0 => {
            eprintln!("[roundtrip] before: {:?} title {:?}", live(app), title(app));
            save(app, &run.dir, "roundtrip-before.png");
            let target = json!({ "slide": 6, "block": 1 });
            app.run("block.text", json!({ "target": target, "html": "<i>Stieltjes</i> transform, restated" }));
            app.run("block.style", json!({ "target": target, "set": { "fontSize": "60px" } }));
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 8.0 => {
            eprintln!("[roundtrip] after edits: {:?} title {:?}", live(app), title(app));
            save(app, &run.dir, "roundtrip-after.png");
            let out = run.dir.join("edited.lys");
            let r = app.run("file.save_as", json!({ "path": out }));
            eprintln!("[roundtrip] saved: {r:?}");
            app.run(
                "block.text",
                json!({ "target": { "slide": 6, "block": 1 }, "html": "<i>Stieltjes</i> transform, again" }),
            );
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 3.0 => {
            eprintln!(
                "[roundtrip] after in-place redraw: {:?} title {:?} errors {:?}",
                live(app),
                title(app),
                app.errors
            );
            save(app, &run.dir, "roundtrip-inplace.png");
            app.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 4;
        }
        _ => {}
    }
}

fn edit(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    use lythos_ui::{KeyMods, StageInput};
    let key = |app: &mut LythosApp, k: StageKey, shift: bool| {
        app.send_stage_input(StageInput::Key {
            key: k,
            down: true,
            mods: KeyMods { shift, ..Default::default() },
        });
        app.send_stage_input(StageInput::Key {
            key: k,
            down: false,
            mods: KeyMods { shift, ..Default::default() },
        });
    };
    let title = |app: &LythosApp| app.session.active().and_then(|d| d.text()?.slides[6].blocks[1].title.clone());
    match run.step {
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 3.0 => {
            // Click into the title: stage pixel (200, 190) is inside it on this card.
            app.begin_edit(6, 1, Some((200, 190)));
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 1.0 => {
            app.send_stage_message(&lythos_ui::bridge::StageCommand::EditSelectAll);
            app.send_stage_input(StageInput::Text("Edited in place".into()));
            run.mark = t;
            run.step = 3;
        }
        3 if t > run.mark + 1.0 => {
            for _ in 0..5 {
                key(app, StageKey::Left, true);
            }
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 1.0 => {
            app.edit_exec("italic");
            run.mark = t;
            run.step = 5;
        }
        5 if t > run.mark + 1.0 => {
            eprintln!(
                "[edit] sel state {:?} · typed so far {:?}",
                app.edit.active.as_ref().map(|e| e.state),
                app.edit.active.as_ref().map(|e| e.html.clone())
            );
            key(app, StageKey::Right, false);
            key(app, StageKey::Enter, false);
            app.send_stage_input(StageInput::Text("second line".into()));
            run.mark = t;
            run.step = 6;
        }
        6 if t > run.mark + 1.5 => {
            save(app, &run.dir, "edit-during.png");
            eprintln!("[edit] page text before ending: {:?}", app.edit.active.as_ref().map(|e| e.html.clone()));
            eprintln!("[edit] engine title before ending: {:?}", title(app));
            app.end_edit();
            run.mark = t;
            run.step = 7;
        }
        7 if t > run.mark + 1.5 => {
            eprintln!(
                "[edit] engine title after ending: {:?} · editing {:?}",
                title(app),
                app.edit.active.is_some()
            );
            save(app, &run.dir, "edit-after.png");
            let h = app.run("edit.history", json!({}));
            eprintln!("[edit] undo history: {:?}", h.map(|h| h["undo"].clone()));
            app.run("edit.undo", json!({}));
            eprintln!("[edit] after undo: {:?}", title(app));
            app.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 8;
        }
        _ => {}
    }
}

fn slide_blocks(app: &LythosApp) -> Vec<lythos_model::Block> {
    app.session.active().and_then(|d| d.text()).map(|t| t.slides[6].blocks.clone()).unwrap_or_default()
}

fn boxes_picture(app: &mut LythosApp, run: &mut Run, t: f32) {
    match run.step {
        0 if t > 6.0 => {
            app.run("nav.goto", json!({ "shot": 6, "travel": false }));
            run.mark = t;
            run.step = 1;
        }
        1 if t > run.mark + 3.0 => {
            let (w, h) = (120usize, 80usize);
            let mut rgba = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                for x in 0..w {
                    rgba.extend_from_slice(&[(x * 2) as u8, (y * 3) as u8, 160, 255]);
                }
            }
            let set = arboard::Clipboard::new()
                .and_then(|mut c| c.set_image(arboard::ImageData { width: w, height: h, bytes: rgba.into() }));
            eprintln!("[boxes] clipboard image set: {:?}", set.is_ok());
            let pasted = app.paste_picture();
            eprintln!("[boxes] pasted a picture: {pasted}");
            run.mark = t;
            run.step = 2;
        }
        2 if t > run.mark + 6.0 => {
            let blocks = slide_blocks(app);
            let pic = blocks.iter().position(|b| b.img.is_some());
            eprintln!("[boxes] picture block: {:?} box {:?}", pic, pic.and_then(|i| blocks[i].box_.clone()));
            save(app, &run.dir, "boxes-picture.png");
            let out = run.dir.join("boxes.lys");
            eprintln!("[boxes] saved: {:?}", app.run("file.save_as", json!({ "path": out })).is_some());
            if let Ok((a, _)) = lythos_archive::Archive::open(&out) {
                eprintln!(
                    "[boxes] saved members under media/: {:?}",
                    a.iter()
                        .filter(|(p, _)| p.starts_with("media/"))
                        .map(|(p, e)| (p.to_owned(), e.bytes.len()))
                        .collect::<Vec<_>>()
                );
            }
            run.sub = 0;
            run.mark = t;
            run.step = 3;
        }
        _ => {}
    }
}

fn boxes_insert(app: &mut LythosApp, run: &mut Run, t: f32) {
    use lythos_ui::StageInput;
    let kinds = lythos_model::BoxKind::ALL;
    match run.step {
        3 if t > run.mark + 1.6 => {
            let k = kinds[run.sub];
            let r = app.run("insert.box", json!({ "slide": 6, "kind": k.id() }));
            let idx = r.and_then(|r| r["block"].as_u64()).unwrap_or(0) as usize;
            run.edit_idx = idx;
            run.mark = t;
            run.step = 4;
        }
        4 if t > run.mark + 1.2 => {
            app.begin_edit(6, run.edit_idx, None);
            run.mark = t;
            run.step = 5;
        }
        5 if t > run.mark + 0.8 => {
            app.send_stage_input(StageInput::Text("Z".into()));
            run.mark = t;
            run.step = 6;
        }
        6 if t > run.mark + 0.6 => {
            app.end_edit();
            run.mark = t;
            run.step = 7;
        }
        7 if t > run.mark + 1.0 => {
            let k = kinds[run.sub];
            let b = &slide_blocks(app)[run.edit_idx];
            let html = b.html.clone().unwrap_or_default();
            let ok = html.contains('Z') && lythos_model::recognise_box(&html) == Some(k);
            eprintln!(
                "[boxes] box {:<7} inserted+edited in place: {ok}  editing={}",
                k.id(),
                app.edit.active.is_some()
            );
            run.sub += 1;
            run.mark = t;
            run.step = if run.sub < kinds.len() { 3 } else { 8 };
        }
        _ => {}
    }
}

fn boxes_drag(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        8 if t > run.mark + 1.0 => {
            app.run("select.clear", json!({}));
            let before: Vec<Option<String>> = slide_blocks(app)
                .iter()
                .take(6)
                .map(|b| b.text.clone().map(|t| t.chars().take(12).collect()))
                .collect();
            eprintln!("[boxes] blocks before drag (text blocks only): {before:?}");
            let rects = app.session.active().map(|d| d.live.rects.clone()).unwrap_or_default();
            let para = rects.block(6, 4).map(|b| b.rect);
            let above = rects.block(6, 2).map(|b| b.rect);
            if let (Some(p), Some(a)) = (para, above) {
                app.drag_stage((p.x + 40.0, p.y + p.h / 2.0), (p.x + 40.0, a.y + 4.0));
            } else {
                eprintln!("[boxes] no rects to drag with: {rects:?}");
            }
            run.mark = t;
            run.step = 9;
        }
        9 if t > run.mark + 1.5 => {
            let after: Vec<Option<String>> = slide_blocks(app)
                .iter()
                .take(6)
                .map(|b| b.text.clone().map(|t| t.chars().take(12).collect()))
                .collect();
            eprintln!("[boxes] blocks after drag: {after:?}");
            let h = app.run("edit.history", json!({}));
            eprintln!(
                "[boxes] last undo step: {:?}",
                h.and_then(|h| h["undo"].as_array().and_then(|a| a.last().cloned()))
            );
            save(app, &run.dir, "boxes-final.png");
            eprintln!("[boxes] errors: {:?}", app.errors);
            app.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 10;
        }
        _ => {}
    }
}
