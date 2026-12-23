//! The bottom strip when it is not showing notes: one play/pause button. The deck just goes or
//! it does not; there is no track to seek on and no clock.

use egui::{Rect, Sense, Stroke, Ui, pos2, vec2};
use lythos_chrome::theme::{self, Tokens};

use crate::app::LythosApp;

pub fn show(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    let Some(d) = app.session.active() else { return };
    let Some(shot) = d.live.shots.get(d.live.cur).cloned() else {
        ui.label(egui::RichText::new("Play and pause appear once the stage has started.").font(theme::font(12.0)).color(t.text_dim));
        return;
    };
    let (cur_idx, total) = (d.live.cur, d.live.shots.len());
    let rect = ui.max_rect();
    // An "On key" shot that has arrived waits: the button starts it, as a key does in a show.
    let waiting = app.shot_waiting() && !app.presenting();
    let playing = app.ui.playing && !waiting;
    let btn = Rect::from_center_size(pos2(rect.min.x + 18.0, rect.center().y), vec2(30.0, 30.0));
    let resp = ui.interact(btn, ui.scope_id().with("tl_play"), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, if playing { "Pause" } else { "Play" }));
    ui.painter().circle(btn.center(), 15.0, if resp.hovered() { t.hover } else { t.card }, Stroke::new(1.0, t.card_border));
    let c = btn.center();
    if playing {
        for dx in [-3.5, 3.5] {
            ui.painter().rect_filled(Rect::from_center_size(pos2(c.x + dx, c.y), vec2(3.0, 10.0)), 1.0, t.text);
        }
    } else {
        ui.painter().add(egui::Shape::convex_polygon(
            vec![pos2(c.x - 3.0, c.y - 6.0), pos2(c.x - 3.0, c.y + 6.0), pos2(c.x + 6.0, c.y)],
            t.text,
            Stroke::NONE,
        ));
    }
    if resp.on_hover_text(if playing { "Pause the animation" } else { "Play the animation" }).clicked() {
        if waiting {
            if !app.ui.playing {
                app.ui.playing = true;
                app.set_playing(true);
            }
            app.run("nav.next", serde_json::json!({}));
        } else {
            app.ui.playing = !playing;
            app.set_playing(!playing);
        }
    }
    ui.painter().text(
        pos2(btn.max.x + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        format!("Shot {} of {} · {}", cur_idx + 1, total, shot.key),
        theme::font(12.0),
        t.text_dim,
    );
}
