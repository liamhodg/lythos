//! The `chat` scenario: the selected agent is given the prompt in the file named by
//! `LYTHOS_PROMPT`, works on the open deck through its own tools, and the result is saved to
//! `LYTHOS_OUT`. Report progress without logging prompts or replies.

use lythos_ui::{ChatLine, LythosApp};
use serde_json::json;

use super::Run;

pub fn tick(app: &mut LythosApp, run: &mut Run, t: f32, ctx: &egui::Context) {
    match run.step {
        0 => {
            if t < 6.0 {
                return;
            }
            let prompt = std::env::var("LYTHOS_PROMPT")
                .ok()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default();
            app.chat.input = prompt;
            app.chat_send();
            run.step = 1;
            run.mark = t;
        }
        1 => {
            while run.sub < app.chat.log.len() {
                match &app.chat.log[run.sub] {
                    ChatLine::User(_) => eprintln!("[chat] sent"),
                    ChatLine::Assistant(_) => eprintln!("[chat] received reply"),
                    ChatLine::Tool(_) => eprintln!("[chat] tool call"),
                    ChatLine::Note(_) => eprintln!("[chat] note"),
                    ChatLine::Error(_) => eprintln!("[chat] request failed"),
                }
                run.sub += 1;
            }
            if !app.chat.is_running() && t > run.mark + 3.0 {
                run.step = 2;
                run.mark = t;
            }
        }
        2 => {
            if t < run.mark + 4.0 {
                return;
            }
            if let Ok(out) = std::env::var("LYTHOS_OUT") {
                app.run("file.save_as", json!({ "path": out }));
            }
            eprintln!("[chat] finished after {:.0} s", t - 6.0);
            app.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            run.step = 99;
        }
        _ => {}
    }
}
