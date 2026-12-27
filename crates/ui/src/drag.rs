//! Previews go straight to the page. Only release creates an undo step.

use lythos_engine::{Rect, StageDimensions, Target};
use lythos_model::{BlockBox, Kind};
use serde_json::json;

use crate::app::{LythosApp, SelectedBlock};
use crate::bridge::StageCommand;
use crate::gesture::{self, Handle};

pub(crate) struct Drag {
    start: (f64, f64),
    pub orig: Rect,
    pub preview: Rect,
    pub moved: bool,
    pub action: DragAction,
}

pub(crate) enum DragAction {
    Move(MoveDrag),
    Resize { target: SelectedBlock, handle: Handle, orig_font: Option<f64> },
    Card { slide: usize },
    Marquee { additive: bool },
}

impl Drag {
    fn new(start: (f64, f64), orig: Rect, action: DragAction) -> Self {
        Self { start, orig, preview: orig, moved: false, action }
    }

    pub fn resize_style(&self) -> Option<(&'static str, f64)> {
        let DragAction::Resize { target, handle, orig_font } = self.action else { return None };
        if handle.is_corner() && matches!(target.kind, Kind::Title | Kind::Text | Kind::Tag) {
            Some(("fontSize", orig_font? * self.preview.w / self.orig.w))
        } else if !target.free {
            Some(("maxWidth", self.preview.w))
        } else {
            None
        }
    }
}

fn placement(rect: Rect, dims: StageDimensions) -> BlockBox {
    let (x, y, w) = gesture::to_box_percent(rect, dims.w, dims.h);
    BlockBox { x, y, w }
}

pub(crate) fn touched(rects: &lythos_engine::Rects, area: Rect) -> Vec<Target> {
    let meets = |r: &Rect| r.x < area.x + area.w && r.x + r.w > area.x && r.y < area.y + area.h && r.y + r.h > area.y;
    let mut out = Vec::new();
    if let Some(card) = &rects.card {
        out.extend(rects.blocks.iter().filter(|b| meets(&b.rect)).map(|b| Target::Block { slide: card.slide, block: b.index }));
    }
    out.extend(
        rects.labels.iter().filter(|l| meets(&l.rect)).map(|l| Target::Label { id: if l.id.is_empty() { l.text.clone() } else { l.id.clone() } }),
    );
    out
}

pub(crate) struct MoveDrag {
    pub slide: usize,
    pub block: usize,
    pub free: bool,
    pub blocks: Vec<(usize, Rect)>,
    pub card: Option<Rect>,
    pub guides: (Option<f64>, Option<f64>),
    pub drop: Option<usize>,
    pub detach: bool,
    pub others: Vec<(usize, Rect)>,
}

impl LythosApp {
    fn visible_selection(&self) -> Option<(SelectedBlock, &lythos_engine::BlockRect)> {
        let target = self.selected_block()?;
        let rect = self.session.active()?.live.rects.block(target.slide, target.block)?;
        Some((target, rect))
    }

    pub(crate) fn selection_handles(&self) -> Option<(Rect, &'static [Handle])> {
        let (target, r) = self.visible_selection()?;
        Some((r.rect, gesture::handles_for(target.kind != Kind::Tex)))
    }

    pub(crate) fn begin_drag(&mut self, at: (f64, f64), handle_radius: f64) -> bool {
        // Handles win over anything underneath them.
        if let Some((target, r)) = self.visible_selection()
            && let Some(handle) = gesture::hit_handle(r.rect, gesture::handles_for(target.kind != Kind::Tex), at.0, at.1, handle_radius)
        {
            self.drag = Some(Drag::new(at, r.rect, DragAction::Resize { target, handle, orig_font: r.font_px }));
            return true;
        }
        let Some(d) = self.session.active() else { return false };
        match crate::bridge::hit_test(&d.live.rects, at.0, at.1) {
            crate::bridge::Hit::Element(t @ Target::Block { slide, block }) => {
                if !d.selection.targets.contains(&t) {
                    self.run("select.set", json!({ "targets": [t] }));
                }
                let Some(d) = self.session.active() else { return false };
                let rects = &d.live.rects;
                let Some(orig) = rects.block(slide, block).map(|r| r.rect) else { return false };
                let blocks: Vec<_> = rects.blocks.iter().map(|b| (b.index, b.rect)).collect();
                let others =
                    blocks.iter().copied().filter(|&(i, _)| i != block && d.selection.targets.contains(&Target::Block { slide, block: i })).collect();
                let action = DragAction::Move(MoveDrag {
                    slide,
                    block,
                    blocks,
                    others,
                    free: d.block(slide, block).is_some_and(|b| b.box_.is_some()),
                    card: rects.card.map(|c| c.rect),
                    guides: (None, None),
                    drop: None,
                    detach: false,
                });
                self.drag = Some(Drag::new(at, orig, action));
                true
            }
            crate::bridge::Hit::Element(t @ Target::Card { slide }) => {
                let Some(c) = d.live.rects.card else { return false };
                self.run("select.set", json!({ "targets": [t] }));
                self.drag = Some(Drag::new(at, c.rect, DragAction::Card { slide }));
                true
            }
            crate::bridge::Hit::Element(t) => {
                self.run("select.set", json!({ "targets": [t] }));
                false
            }
            crate::bridge::Hit::Scene => {
                let rect = Rect { x: at.0, y: at.1, w: 0.0, h: 0.0 };
                self.drag = Some(Drag::new(at, rect, DragAction::Marquee { additive: false }));
                true
            }
            _ => false,
        }
    }

    pub(crate) fn update_drag(&mut self, at: (f64, f64), dims: StageDimensions, shift: bool, no_snap: bool) {
        let Some(drag) = &mut self.drag else { return };
        let (dx, dy) = (at.0 - drag.start.0, at.1 - drag.start.1);
        drag.moved |= dx.abs() > 2.0 || dy.abs() > 2.0;
        if !drag.moved {
            return;
        }
        let orig = drag.orig;
        drag.preview = match &mut drag.action {
            DragAction::Move(m) if m.free || !m.others.is_empty() => {
                let mut horizontal = Vec::new();
                let mut vertical = Vec::new();
                if self.ui.snap_blocks && !no_snap {
                    for (i, r) in &m.blocks {
                        if *i != m.block && !m.others.iter().any(|(o, _)| o == i) {
                            horizontal.push((r.x, r.x + r.w));
                            vertical.push((r.y, r.y + r.h));
                        }
                    }
                }
                let card = m.card.filter(|_| self.ui.snap_card);
                let mut xs = gesture::guide_lines(dims.w, card.map(|c| (c.x, c.x + c.w)), &horizontal);
                let mut ys = gesture::guide_lines(dims.h, card.map(|c| (c.y, c.y + c.h)), &vertical);
                if !self.ui.snap_centre {
                    xs.retain(|v| (v - dims.w / 2.0).abs() > 1e-6);
                    ys.retain(|v| (v - dims.h / 2.0).abs() > 1e-6);
                }
                let mv = gesture::move_rect(orig, dx, dy, shift, &xs, &ys, no_snap);
                m.guides = (mv.guide_x, mv.guide_y);
                mv.rect
            }
            DragAction::Move(m) => {
                m.detach = m.card.is_some_and(|c| gesture::detached(c, at.0, at.1));
                m.drop = (!m.detach).then(|| gesture::insertion_index(&m.blocks, m.block, at.1));
                Rect { x: orig.x + dx, y: orig.y + dy, ..orig }
            }
            DragAction::Resize { target, handle, .. } => {
                let keep = target.kind != Kind::Tag && handle.is_corner();
                gesture::resize_rect(*handle, orig, dx, dy, keep, 40.0)
            }
            DragAction::Marquee { additive } => {
                *additive = shift;
                Rect { x: at.0.min(drag.start.0), y: at.1.min(drag.start.1), w: dx.abs(), h: dy.abs() }
            }
            DragAction::Card { .. } => Rect { x: orig.x + dx, y: orig.y + dy, ..orig },
        };
        self.preview_drag(dims);
    }

    fn preview_drag(&mut self, dims: StageDimensions) {
        let Some(drag) = &self.drag else { return };
        let (slide, block, free) = match &drag.action {
            DragAction::Move(m) if m.free && m.others.is_empty() => (m.slide, m.block, true),
            DragAction::Resize { target, .. } => (target.slide, target.block, target.free),
            _ => return,
        };
        let Some((_, page)) = self.live else { return };
        let Some(d) = self.session.active().filter(|d| d.has_runtime()) else { return };
        let Some(mut data) = d.block(slide, block).cloned() else { return };
        if free {
            data.box_ = Some(placement(drag.preview, dims));
        }
        if let Some((key, px)) = drag.resize_style() {
            data.style.get_or_insert_with(Default::default).insert(key.into(), format!("{}vw", px / dims.w * 100.0));
        }
        self.stage.send(page, &StageCommand::SetBlock { slide, block, data: &data }.wire());
    }

    pub(crate) fn finish_drag(&mut self, dims: StageDimensions) {
        let Some(drag) = self.drag.take().filter(|d| d.moved) else { return };
        match drag.action {
            DragAction::Move(m) if !m.others.is_empty() => {
                let (dx, dy) = (drag.preview.x - drag.orig.x, drag.preview.y - drag.orig.y);
                let items: Vec<_> = std::iter::once((m.block, drag.orig))
                    .chain(m.others.iter().copied())
                    .map(|(block, r)| {
                        let at = placement(Rect { x: r.x + dx, y: r.y + dy, ..r }, dims);
                        json!({ "target": { "slide": m.slide, "block": block }, "box": at })
                    })
                    .collect();
                self.run("block.boxes", json!({ "items": items }));
            }
            DragAction::Marquee { additive } => {
                let Some(d) = self.session.active() else { return };
                let mut targets = if additive { d.selection.targets.clone() } else { Vec::new() };
                for t in touched(&d.live.rects, drag.preview) {
                    if !targets.contains(&t) {
                        targets.push(t);
                    }
                }
                self.run("select.set", json!({ "targets": targets }));
            }
            DragAction::Move(m) => {
                let target = json!({ "slide": m.slide, "block": m.block });
                if m.free || m.detach {
                    if self.run("block.box", json!({ "target": target, "box": placement(drag.preview, dims) })).is_none() {
                        self.redraw_block(m.slide, m.block);
                    }
                } else if let Some(to) = m.drop.filter(|&to| to != m.block) {
                    self.run("block.move", json!({ "target": target, "to": to }));
                } else {
                    self.redraw_block(m.slide, m.block);
                }
            }
            DragAction::Resize { target, .. } => {
                let style = drag.resize_style();
                if !target.free && style.is_none() {
                    return;
                }
                let mut p = json!({ "target": { "slide": target.slide, "block": target.block } });
                if target.free {
                    p["box"] = json!(placement(drag.preview, dims));
                }
                if let Some((key, px)) = style {
                    let px = if key == "fontSize" { (px * 10.0).round() / 10.0 } else { px };
                    p["set"] = json!({ (key): format!("{px:.1}px") });
                }
                if self.run("block.place", p).is_none() {
                    self.redraw_block(target.slide, target.block);
                }
            }
            DragAction::Card { slide } => {
                self.run("card.box", json!({ "slide": slide, "box": placement(drag.preview, dims) }));
            }
        }
    }

    fn redraw_block(&mut self, slide: usize, block: usize) {
        let Some((_, page)) = self.live else { return };
        let Some(d) = self.session.active().filter(|d| d.has_runtime()) else { return };
        if let Some(data) = d.block(slide, block) {
            self.stage.send(page, &StageCommand::SetBlock { slide, block, data }.wire());
        }
    }

    pub(crate) fn cancel_drag(&mut self) {
        let Some(drag) = self.drag.take() else { return };
        match drag.action {
            DragAction::Move(m) => self.redraw_block(m.slide, m.block),
            DragAction::Resize { target, .. } => self.redraw_block(target.slide, target.block),
            _ => {}
        }
    }

    pub(crate) fn nudge(&mut self, dx: i32, dy: i32, shift: bool, dims: StageDimensions) {
        let step = if shift { 10.0 } else { 1.0 };
        let Some((s, _)) = self.visible_selection() else {
            self.nudge_several(f64::from(dx) * step, f64::from(dy) * step, dims);
            return;
        };
        if s.free {
            let Some(d) = self.session.active() else { return };
            let Some(b) = d.block(s.slide, s.block).and_then(|b| b.box_.as_ref()) else {
                return;
            };
            let nx = b.x + f64::from(dx) * step / dims.w * 100.0;
            let ny = b.y + f64::from(dy) * step / dims.h * 100.0;
            self.run("block.box", json!({ "target": { "slide": s.slide, "block": s.block }, "box": { "x": nx, "y": ny, "w": b.w } }));
        } else if dy != 0 {
            let to = if dy < 0 { s.block.checked_sub(1) } else { Some(s.block + 1) };
            if let Some(to) = to {
                let n = self.session.active().and_then(|d| d.slide(s.slide)).map_or(0, |sl| sl.blocks.len());
                if to < n {
                    self.run("block.move", json!({ "target": { "slide": s.slide, "block": s.block }, "to": to }));
                }
            }
        }
    }

    fn nudge_several(&mut self, dx: f64, dy: f64, dims: StageDimensions) {
        let Some(d) = self.session.active() else { return };
        if d.selection.targets.len() < 2 {
            return;
        }
        let items: Vec<_> = d
            .selection
            .blocks()
            .filter_map(|(slide, block)| {
                let r = d.live.rects.block(slide, block)?.rect;
                let stored = d.block(slide, block)?.box_.as_ref();
                // A placed block steps from where it is stored: the page's rects lag a frame.
                let (x, y, w) = stored.map_or_else(|| gesture::to_box_percent(r, dims.w, dims.h), |b| (b.x, b.y, b.w));
                Some(json!({ "target": { "slide": slide, "block": block }, "box": { "x": x + dx / dims.w * 100.0, "y": y + dy / dims.h * 100.0, "w": w } }))
            })
            .collect();
        if !items.is_empty() {
            self.run("block.boxes", json!({ "items": items }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NullLog, NullStage, Services};
    use lythos_engine::{BlockRect, CardRect, ShotInfo};
    use std::{cell::RefCell, rc::Rc};

    const DIMS: StageDimensions = StageDimensions { w: 1600.0, h: 900.0 };

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    fn setup() -> (LythosApp, Rc<RefCell<NullLog>>) {
        let log = Rc::new(RefCell::new(NullLog::default()));
        let mut app = LythosApp::new(Box::new(NullStage::with_log(log.clone())), Services::default());
        let path = format!("{}/../../fixtures/free-decompression-v3.lys", env!("CARGO_MANIFEST_DIR"));
        app.run("file.open", json!({ "path": path })).expect("open");
        let mut deck = app.session.doc().expect("deck").clone();
        deck.card_check = false;
        app.session.close_document(0);
        app.session.add_document(deck);
        let ctx = egui::Context::default();
        app.logic(&ctx);
        let uid = app.session.active().expect("deck").uid;
        let shots: Vec<ShotInfo> = (0..8).map(|i| ShotInfo { key: format!("k{i}"), card: i, poster: 7.0, ..Default::default() }).collect();
        app.session.stage_ready(uid, shots, 2, vec![]);
        app.session.stage_nav(uid, 6);
        let blocks = [
            (0, r(90.0, 91.0, 174.7, 42.5)),
            (1, r(90.0, 149.5, 572.0, 96.8)),
            (2, r(90.0, 264.3, 572.0, 68.7)),
            (3, r(90.0, 351.0, 572.0, 68.7)),
            (4, r(90.0, 435.7, 572.0, 112.2)),
            (5, r(90.0, 561.9, 572.0, 57.4)),
        ];
        app.session.stage_rects(
            uid,
            lythos_engine::Rects {
                shot: 6,
                card: Some(CardRect { slide: 6, rect: r(56.0, 63.0, 640.0, 584.3) }),
                blocks: blocks
                    .iter()
                    .map(|(i, rc)| BlockRect { index: *i, rect: *rc, font_px: Some(if *i == 1 { 43.2 } else { 23.0 }), look: Default::default() })
                    .collect(),
                ..Default::default()
            },
        );
        (app, log)
    }

    fn blocks(app: &LythosApp) -> Vec<lythos_model::Block> {
        app.session.active().and_then(|d| d.text.clone()).map(|t| t.slides[6].blocks.clone()).unwrap_or_default()
    }

    fn undo_count(app: &mut LythosApp) -> usize {
        app.run("edit.history", json!({})).map_or(0, |h| h["undo"].as_array().map_or(0, Vec::len))
    }

    fn drag(app: &mut LythosApp, from: (f64, f64), to: (f64, f64), shift: bool, no_snap: bool) {
        assert!(app.begin_drag(from, 8.0), "a drag should begin at {from:?}");
        for i in 1..=4 {
            let f = f64::from(i) / 4.0;
            app.update_drag((from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f), DIMS, shift, no_snap);
        }
        app.finish_drag(DIMS);
    }

    #[test]
    fn pressing_a_block_selects_it_and_a_press_without_movement_changes_nothing() {
        let (mut app, _log) = setup();
        let before = undo_count(&mut app);
        assert!(app.begin_drag((300.0, 450.0), 8.0));
        assert_eq!(app.session.active().unwrap().selection.targets, [Target::Block { slide: 6, block: 4 }]);
        app.update_drag((301.0, 450.5), DIMS, false, false);
        app.finish_drag(DIMS);
        assert_eq!(undo_count(&mut app), before, "a click is not a gesture");
        assert!(app.begin_drag((1200.0, 800.0), 8.0));
        assert!(matches!(app.drag.as_ref().map(|d| &d.action), Some(DragAction::Marquee { .. })));
        app.finish_drag(DIMS);
    }

    #[test]
    fn dragging_a_paragraph_above_another_block_reorders_the_blocks_in_one_step() {
        let (mut app, _log) = setup();
        let want_text = blocks(&app)[4].text.clone();
        drag(&mut app, (300.0, 450.0), (300.0, 270.0), false, false);
        let after = blocks(&app);
        assert_eq!(after[2].text, want_text, "the paragraph now sits where block 2 was");
        assert_eq!(undo_count(&mut app), 1);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(blocks(&app)[4].text, want_text);
    }

    #[test]
    fn dropping_a_flow_block_back_where_it_was_does_nothing() {
        let (mut app, log) = setup();
        let before = undo_count(&mut app);
        drag(&mut app, (300.0, 450.0), (300.0, 470.0), false, false);
        assert_eq!(undo_count(&mut app), before);
        assert!(log.borrow().sent.iter().all(|m| m["op"] != "block.set"), "no preview without the runtime, and nothing to restore");
    }

    #[test]
    fn dragging_far_outside_the_card_releases_the_block_as_a_free_one() {
        let (mut app, _log) = setup();
        drag(&mut app, (300.0, 450.0), (1100.0, 300.0), false, false);
        let b = &blocks(&app)[4];
        let bx = b.box_.as_ref().expect("placed freely");
        assert!(bx.x > 40.0, "dropped to the right of the card: {bx:?}");
        assert!(app.session.active().unwrap().has_runtime(), "free placement brings the runtime with it");
        assert_eq!(undo_count(&mut app), 1, "the runtime and the placement are one step");
    }

    fn free_app() -> (LythosApp, Rc<RefCell<NullLog>>) {
        let (mut app, log) = setup();
        app.run("block.box", json!({ "target": { "slide": 6, "block": 4 }, "box": { "x": 30.0, "y": 50.0, "w": 30.0 } })).expect("place");
        let uid = app.session.active().unwrap().uid;
        let mut rs = app.session.active().unwrap().live.rects.clone();
        if let Some(b) = rs.blocks.iter_mut().find(|b| b.index == 4) {
            b.rect = r(480.0, 450.0, 480.0, 112.2);
        }
        app.session.stage_rects(uid, rs);
        log.borrow_mut().sent.clear();
        (app, log)
    }

    #[test]
    fn dragging_a_free_block_moves_its_placement_with_a_live_preview_and_one_undo_step() {
        let (mut app, log) = free_app();
        let before = undo_count(&mut app);
        drag(&mut app, (600.0, 480.0), (700.0, 480.0), false, true);
        let bx = blocks(&app)[4].box_.clone().expect("still free");
        assert!((bx.x - (30.0 + 100.0 / 16.0)).abs() < 0.02, "100 stage px is 6.25%: {bx:?}");
        assert!((bx.y - 50.0).abs() < 0.02 && (bx.w - 30.0).abs() < 0.02);
        assert_eq!(undo_count(&mut app), before + 1);
        let previews = log.borrow().sent.iter().filter(|m| m["op"] == "block.set").count();
        assert!(previews >= 4, "the page was redrawn while dragging: {previews}");
    }

    #[test]
    fn shift_keeps_a_free_move_on_one_axis_and_ctrl_turns_snapping_off() {
        let (mut app, _log) = free_app();
        drag(&mut app, (600.0, 480.0), (660.0, 500.0), true, true);
        let bx = blocks(&app)[4].box_.clone().unwrap();
        assert!((bx.y - 50.0).abs() < 0.02, "Shift: only x moved: {bx:?}");
        assert!((bx.x - (30.0 + 60.0 / 16.0)).abs() < 0.02);
    }

    #[test]
    fn a_free_move_snaps_to_the_stage_centre_unless_snapping_is_off() {
        let (mut app, _log) = free_app();
        // The block is 480 wide at x 480: dragging by +83 puts its centre (803) within 6 px of 800.
        drag(&mut app, (600.0, 480.0), (683.0, 480.0), false, false);
        let bx = blocks(&app)[4].box_.clone().unwrap();
        assert!((bx.x / 100.0 * 1600.0 + bx.w / 100.0 * 1600.0 / 2.0 - 800.0).abs() < 0.5, "centred on the stage: {bx:?}");
        let (mut app2, _l) = free_app();
        drag(&mut app2, (600.0, 480.0), (683.0, 480.0), false, true);
        let bx = blocks(&app2)[4].box_.clone().unwrap();
        assert!((bx.x / 100.0 * 1600.0 - 563.0).abs() < 0.5, "exact when snapping is off: {bx:?}");
    }

    #[test]
    fn the_right_handle_of_a_flow_block_sets_its_maximum_width() {
        let (mut app, log) = setup();
        app.run("deck.runtime", json!({})).unwrap();
        app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 4 }] })).unwrap();
        drag(&mut app, (662.0, 491.8), (562.0, 491.8), false, true);
        let w = blocks(&app)[4].style.as_ref().and_then(|s| s.get("maxWidth")).cloned().expect("a maximum width");
        assert_eq!(w, "29.5vw", "472 px of a 1600 px stage, stored in viewport units");
        let log = log.borrow();
        let preview = log.sent.iter().rev().find(|m| m["op"] == "block.set").unwrap();
        assert_eq!(preview["data"]["style"]["maxWidth"], w);
    }

    #[test]
    fn a_text_corner_scales_the_font_and_nothing_else_in_one_step() {
        let (mut app, _log) = setup();
        app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] })).unwrap();
        let before = undo_count(&mut app);
        drag(&mut app, (662.0, 246.3), (948.0, 246.3), false, true);
        let b = &blocks(&app)[1];
        let st = b.style.as_ref().unwrap();
        assert_eq!(st.get("fontSize").map(String::as_str), Some("4.05vw"), "43.2 px x 1.5 = 64.8 px, stored as 4.05vw: {st:?}");
        assert!(st.get("maxWidth").is_none(), "a text corner scales the type, not the width");
        assert_eq!(undo_count(&mut app), before + 1, "the runtime install and the resize are one step");
    }

    #[test]
    fn nudging_moves_a_free_block_one_pixel_or_ten_with_shift_and_reorders_a_flow_block() {
        let (mut app, _log) = free_app();
        app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 4 }] })).unwrap();
        app.nudge(1, 0, false, DIMS);
        let x1 = blocks(&app)[4].box_.clone().unwrap().x;
        assert!((x1 - (30.0 + 1.0 / 16.0)).abs() < 0.02, "{x1}");
        app.nudge(0, 1, true, DIMS);
        let y = blocks(&app)[4].box_.clone().unwrap().y;
        assert!((y - (50.0 + 10.0 / 9.0)).abs() < 0.02, "{y}");
        let (mut app2, _l) = setup();
        app2.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 3 }] })).unwrap();
        let moved = blocks(&app2)[3].html.clone();
        app2.nudge(0, -1, false, DIMS);
        assert_eq!(blocks(&app2)[2].html, moved);
        app2.nudge(1, 0, false, DIMS);
        assert_eq!(undo_count(&mut app2), 1, "Left and Right do nothing to a flow block");
    }

    #[test]
    fn dragging_a_cards_edge_moves_the_card() {
        let (mut app, _log) = setup();
        drag(&mut app, (56.0, 300.0), (156.0, 340.0), false, true);
        let c = app.session.active().unwrap().text.as_ref().unwrap().slides[6].box_.clone().expect("the card has a placement");
        assert!((c.x.unwrap() - (56.0 + 100.0) / 16.0).abs() < 0.02 && (c.y.unwrap() - (63.0 + 40.0) / 9.0).abs() < 0.02, "{c:?}");
        assert_eq!(app.session.active().unwrap().selection.targets, [Target::Card { slide: 6 }]);
    }

    #[test]
    fn escape_cancels_a_gesture_and_restores_the_page() {
        let (mut app, log) = free_app();
        assert!(app.begin_drag((600.0, 480.0), 8.0));
        app.update_drag((700.0, 480.0), DIMS, false, true);
        let before = undo_count(&mut app);
        app.cancel_drag();
        assert!(app.drag.is_none());
        assert_eq!(undo_count(&mut app), before);
        let last = log.borrow().sent.iter().rev().find(|m| m["op"] == "block.set").cloned().unwrap();
        assert!((last["data"]["box"]["x"].as_f64().unwrap() - 30.0).abs() < 0.02, "the page shows the original placement again");
    }

    #[test]
    fn a_drag_with_real_pointer_events_ends_on_the_release() {
        let (app, _log) = setup();
        let mut h =
            egui_kittest::Harness::builder().with_size(egui::vec2(1500.0, 900.0)).build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
        h.run();
        let (rect, size) = h.state().last_stage.expect("the stage was drawn");
        let at =
            |x: f64, y: f64| egui::pos2(rect.min.x + x as f32 / size.w as f32 * rect.width(), rect.min.y + y as f32 / size.h as f32 * rect.height());
        let before = undo_count(h.state_mut());
        let (from, to) = (at(300.0, 450.0), at(300.0, 270.0));
        h.event(egui::Event::PointerMoved(from));
        h.step();
        h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
        h.step();
        for i in 1..=6 {
            let f = i as f32 / 6.0;
            h.event(egui::Event::PointerMoved(from + (to - from) * f));
            h.step();
        }
        assert!(h.state().drag.is_some(), "the drag is under way");
        h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
        h.step();
        h.step();
        assert!(h.state().drag.is_none(), "the release ends the drag");
        assert_eq!(undo_count(h.state_mut()), before + 1, "and the move is one undo step");
    }

    #[test]
    fn a_box_drawn_over_several_blocks_selects_them_and_they_move_together_in_one_step() {
        let (mut app, _log) = setup();
        let want = touched(&app.session.active().unwrap().live.rects, r(0.0, 0.0, 1600.0, 900.0));
        let blocks_caught = want.iter().filter(|t| matches!(t, Target::Block { .. })).count();
        assert!(blocks_caught > 1);
        assert!(app.begin_drag((1599.0, 899.0), 8.0));
        app.update_drag((0.0, 0.0), DIMS, false, false);
        app.finish_drag(DIMS);
        assert_eq!(app.session.active().unwrap().selection.targets, want);

        let before = undo_count(&mut app);
        assert!(app.begin_drag((300.0, 450.0), 8.0));
        app.update_drag((340.0, 480.0), DIMS, false, true);
        app.finish_drag(DIMS);
        assert_eq!(undo_count(&mut app), before + 1);
        let placed = blocks(&app).iter().filter(|b| b.box_.is_some()).count();
        assert_eq!(placed, blocks_caught);
    }

    #[test]
    fn a_box_dragged_with_the_pointer_from_empty_stage_selects_what_it_covers() {
        let (app, _log) = setup();
        let mut h =
            egui_kittest::Harness::builder().with_size(egui::vec2(1500.0, 900.0)).build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
        h.run();
        let (rect, size) = h.state().last_stage.expect("the stage was drawn");
        let at =
            |x: f64, y: f64| egui::pos2(rect.min.x + x as f32 / size.w as f32 * rect.width(), rect.min.y + y as f32 / size.h as f32 * rect.height());
        let (from, to) = (at(1590.0, 890.0), at(10.0, 10.0));
        h.event(egui::Event::PointerMoved(from));
        h.step();
        h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
        h.step();
        for i in 1..=6 {
            h.event(egui::Event::PointerMoved(from + (to - from) * (i as f32 / 6.0)));
            h.step();
        }
        h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
        h.step();
        h.step();
        assert!(h.state().drag.is_none());
        assert!(h.state().session.active().unwrap().selection.targets.len() > 1);
    }
}
