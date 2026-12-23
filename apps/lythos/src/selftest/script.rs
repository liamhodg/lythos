//! The `script` scenario: run the commands listed in the JSON file named by `LYTHOS_SCRIPT`, one
//! after another, each followed by its own wait. This is how a deck is built from files with the
//! app's own tools (typeset equations, add labels, freeze, hold the camera, save) rather than by
//! hand-editing the archive.
//!
//! Each step is `{ "cmd": "block.tex", "params": {…}, "wait": 1.0 }`, or `{ "png": "name.png" }` to
//! save the stage, or `{ "export": "dir/name.png", "range": 0 }` to export every slide as images.

use std::cell::RefCell;

use lythos_ui::LythosApp;
use serde_json::{Value, json};

use super::{Run, save};

thread_local! {
    /// The `key` the last command answered with (a new shot's), which later steps name as "$key".
    static KEY: RefCell<String> = const { RefCell::new(String::new()) };
}

fn fill(v: &mut Value) {
    match v {
        Value::String(s) if s == "$key" => *s = KEY.with(|k| k.borrow().clone()),
        Value::Array(a) => a.iter_mut().for_each(fill),
        Value::Object(o) => o.values_mut().for_each(fill),
        _ => {}
    }
}

pub fn tick(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    let Ok(path) = std::env::var("LYTHOS_SCRIPT") else {
        eprintln!("[script] LYTHOS_SCRIPT is not set");
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        run.step = 99;
        return;
    };
    if run.step == 0 {
        if t < 5.0 {
            return;
        }
        run.step = 1;
        run.mark = t;
    }
    if run.step != 1 || t < run.mark || app.export_busy() {
        return;
    }
    let steps: Vec<Value> = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let Some(step) = steps.get(run.sub) else {
        eprintln!("[script] done");
        app.quit_confirmed = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        run.step = 99;
        return;
    };
    run.sub += 1;
    if let Some(cmd) = step.get("cmd").and_then(Value::as_str) {
        let mut params = step.get("params").cloned().unwrap_or(Value::Null);
        fill(&mut params);
        let r = app.run(cmd, params);
        match &r {
            None => eprintln!("[script] {cmd} refused: {:?}", app.errors.last()),
            Some(v) => {
                if let Some(k) = v.get("key").and_then(Value::as_str) {
                    KEY.with(|c| *c.borrow_mut() = k.to_owned());
                }
                if step.get("say").and_then(Value::as_bool).unwrap_or(false) {
                    eprintln!("[script] {cmd} -> {v}");
                }
            }
        }
    }
    if let Some(op) = step.get("camera").and_then(Value::as_str) {
        // The app's own camera tool: it reads the authored camera from the page first, so the
        // script repeats the step once the page has answered.
        let op: &'static str = match op {
            "set" => "set",
            "add_key" => "add_key",
            "orbit" => "orbit",
            "dolly" => "dolly",
            "pan" => "pan",
            "hold" => "hold",
            "axis" => "axis",
            _ => "set",
        };
        app.camera_op(op, step.get("extra").cloned().unwrap_or(Value::Null));
    }
    if let Some(eq) = step.get("equation") {
        // Insert > Equation, then type the source into the LaTeX panel: the page typesets it.
        let slide = eq.get("slide").and_then(Value::as_u64).unwrap_or(0);
        if let Some(r) = app.run("insert.equation", json!({ "slide": slide }))
            && let (Some(sl), Some(bl)) = (r["slide"].as_u64(), r["block"].as_u64())
        {
            app.open_latex(sl as usize, bl as usize);
            if let Some(l) = app.eq.latex.as_mut() {
                l.source = eq.get("tex").and_then(Value::as_str).unwrap_or("").to_owned();
            }
        }
    }
    if step.get("equation_done").is_some() {
        app.close_latex();
    }
    if step.get("errors").is_some() {
        let live = app.session.active().map(|d| d.live.errors.clone()).unwrap_or_default();
        eprintln!("[script] errors {:?} app {:?}", live, app.errors);
    }
    if let Some(png) = step.get("png").and_then(Value::as_str) {
        save(app, &run.dir, png);
    }
    if let Some(out) = step.get("export").and_then(Value::as_str) {
        app.ui.export.kind = 1;
        app.ui.export.range = step.get("range").and_then(Value::as_u64).unwrap_or(0) as usize;
        app.ui.export.moment = step.get("moment").and_then(Value::as_u64).unwrap_or(0) as usize;
        app.ui.export.resolution = 0;
        app.start_export_to(run.dir.join(out));
    }
    run.mark = t + step.get("wait").and_then(Value::as_f64).unwrap_or(0.5) as f32;
}
