//! Where things sit on a card, and what a card holds: anchors, free placement, inserting and
//! removing blocks, pictures, the box gallery, and the block clipboard.

use lythos_model::{Block, BlockBox, BoxKind, DeckText, ItemOp, Kind, Slide, SlideBox};
use serde_json::{Map, Value, json};

use super::block::{Dims, apply_style, block_of, dims, new_id, resolve, resolve_or_selection, trim_num};
use super::str_of;
use super::{CommandSpec, bad, cmd, has_doc};
use crate::{BlockClip, DocState, Request, Result, Selection, Session, Target, now_secs};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("deck.runtime", "Prepare for Layout Editing", ["File", "Info"], None, "{}", has_doc, runtime),
        cmd!(
            "card.layout",
            "Card Anchor",
            ["Home", "Shots"],
            None,
            "{slide?, anchor: top-left|bottom-left|centre|bottom-right|top-right|side|bottom-bar, width?: normal|narrow|small}",
            has_doc,
            card_layout
        ),
        cmd!("card.box", "Move Card", ["Arrange"], None, "{slide?, box: {x?, y?, w?} | null}", has_doc, card_box),
        cmd!("card.notes", "Speaker Notes", ["Slide Show"], None, "{slide?, text}", has_doc, card_notes),
        cmd!("block.insert", "Insert Block", ["Insert"], None, "{slide?, at?, block, free?: bool}", has_doc, insert_block),
        cmd!("block.delete", "Delete", ["Home"], Some("Delete"), "{targets: [{slide, block}]}", has_doc, delete_blocks),
        cmd!("block.move", "Move Block", ["Arrange"], None, "{target, to}", has_doc, move_block),
        cmd!("block.boxes", "Move Blocks", ["Home"], None, "{items: [{target: {slide, block}, box: {x, y, w}}]}", has_doc, block_boxes),
        cmd!("block.box", "Place Freely", ["Arrange"], None, "{target, box: {x, y, w} | null}", has_doc, block_box),
        cmd!(
            "block.place",
            "Place and Size Block",
            ["Arrange"],
            None,
            "{target, box?: {x, y, w} | null, set?: {style…}, unset?: [name]}",
            has_doc,
            block_place
        ),
        cmd!("insert.text", "Insert Text", ["Insert", "Text"], None, "{kind: tag|title|text, free?: bool}", has_doc, insert_text),
        cmd!(
            "insert.picture",
            "Insert Picture",
            ["Insert", "Media"],
            None,
            "{from: path | base64 | member, name?, free?: bool (default true), as_is?: bool}",
            has_doc,
            insert_picture
        ),
        cmd!("block.alt", "Alt Text", ["Picture Format"], None, "{target, text}", has_doc, img_alt),
        cmd!("block.img_replace", "Replace Picture", ["Picture Format"], None, "{target, from: path | base64, name?}", has_doc, img_replace),
        cmd!(
            "insert.box",
            "Insert Box",
            ["Insert", "Boxes"],
            None,
            "{kind: thmb|box|stats|nums|feat|xg|papers|tbl|code|dl|leg|venue, free?: bool}",
            has_doc,
            insert_box
        ),
        cmd!("font.add", "Add Font", ["Design", "Fonts"], None, "{from: path | base64, name?, family?}", has_doc, font_add),
        cmd!("insert.link", "Link", ["Insert", "Links"], Some("Cmd+K"), "{href, target?}", has_doc, insert_link),
        cmd!(
            "box.set",
            "Box Style",
            ["Box Format"],
            None,
            "{target, prop: fill|outline|outlineWidth|radius|shadow|padding, value}",
            has_doc,
            box_set
        ),
        cmd!("box.item_add", "Add Item", ["Box Format"], None, "{target}", has_doc, |s, p| box_item(s, p, "box.item_add")),
        cmd!("box.item_remove", "Remove Item", ["Box Format"], None, "{target, index?: default last}", has_doc, |s, p| box_item(
            s,
            p,
            "box.item_remove"
        )),
        cmd!("box.item_move", "Move Item", ["Box Format"], None, "{target, index, to}", has_doc, |s, p| box_item(s, p, "box.item_move")),
        cmd!("edit.delete", "Delete", ["Home"], None, "{}", has_doc, delete_selected),
        cmd!("edit.duplicate", "Duplicate", ["Home"], Some("Cmd+D"), "{}", has_doc, duplicate),
        cmd!(noundo "edit.copy", "Copy", ["Home", "Clipboard"], Some("Cmd+C"), "{} → {text}", has_doc, copy),
        cmd!("edit.cut", "Cut", ["Home", "Clipboard"], Some("Cmd+X"), "{} → {text}", has_doc, cut),
        cmd!("edit.paste", "Paste", ["Home", "Clipboard"], Some("Cmd+V"), "{text?: marker-prefixed blocks}", has_doc, paste),
        cmd!(noundo "edit.select_all", "Select All", ["Home"], Some("Cmd+A"), "{}", has_doc, select_all),
    ]
}

// ---------------------------------------------------------------- shared helpers

/// The card being looked at: `slide` if given, else the card the current shot shows.
pub(crate) fn current_slide(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    resolve_slide(s, super::opt_usize_param(p, "slide", cmd)?.map(crate::SlideIndex::new), cmd)
}

pub(super) fn resolve_slide(s: &Session, slide: Option<crate::SlideIndex>, cmd: &str) -> Result<usize> {
    if let Some(slide) = slide {
        return Ok(slide.get());
    }
    let d = s.doc()?;
    d.live.shots.get(d.live.cur).map(|sh| sh.card).ok_or_else(|| bad(cmd, "give `slide` (the stage has not reported its shots yet)"))
}

pub(crate) fn slide_of<'a>(t: &'a mut DeckText, i: usize, cmd: &str) -> Result<&'a mut Slide> {
    let n = t.slides.len();
    t.slides.get_mut(i).ok_or_else(|| bad(cmd, format!("no slide {i} (the deck has {n})")))
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn valid_box(cmd: &str, x: f64, y: f64, w: f64) -> Result<BlockBox> {
    if ![x, y, w].iter().all(|v| v.is_finite()) {
        return Err(bad(cmd, "a placement needs numbers"));
    }
    if !(2.5..=100.0).contains(&w) {
        return Err(bad(cmd, "a placed block is between 2.5% and 100% of the stage wide (40 px at least)"));
    }
    if !(-50.0..=150.0).contains(&x) || !(-50.0..=150.0).contains(&y) {
        return Err(bad(cmd, "a block cannot be placed that far off the stage"));
    }
    Ok(BlockBox { x: round2(x), y: round2(y), w: round2(w) })
}

pub(crate) fn needs_runtime(b: &Block) -> bool {
    b.style.is_some() || b.box_.is_some() || b.cls.is_some() || b.hidden.is_some() || matches!(b.kind(), Kind::Tex | Kind::Img)
}

/// One undoable change to the deck's cards. The closure returns the requests it needs; if it
/// installed the runtime the page reloads instead.
pub(crate) fn edit_cards(s: &mut Session, label: &str, runtime: bool, f: impl FnOnce(&mut DocState, Dims) -> Result<Vec<Request>>) -> Result<()> {
    let (reqs, installed) = s.edit(label, |d| {
        let installed = if runtime { d.ensure_runtime()? } else { false };
        let dm = dims(d);
        let r = f(d, dm)?;
        d.touch_text();
        // What was added may hold the deck's first maths.
        Ok((r, super::equation::sync_katex(d)? || installed))
    })?;
    if installed {
        s.push_request(Request::Reload);
    } else {
        for r in reqs {
            s.push_request(r);
        }
    }
    Ok(())
}

/// Bytes named by `from` (a path) or `base64`, with the name to store it under.
fn payload(p: &Value, cmd: &str) -> Result<(Vec<u8>, String)> {
    let bytes = super::file::payload(p, cmd)?.ok_or_else(|| bad(cmd, "give `from` (a path) or `base64`"))?;
    let name = p.get("name").and_then(Value::as_str).or_else(|| p.get("from")?.as_str()?.rsplit(['/', '\\']).next()).unwrap_or("picture");
    Ok((bytes, name.to_owned()))
}

pub(crate) fn selected_blocks(d: &DocState) -> Vec<(usize, usize)> {
    let mut v: Vec<(usize, usize)> =
        d.selection.targets.iter().filter_map(|t| if let Target::Block { slide, block } = t { Some((*slide, *block)) } else { None }).collect();
    // The deck may have changed under the selection.
    v.retain(|&(slide, block)| d.block(slide, block).is_some());
    v.sort_unstable();
    v.dedup();
    v
}

pub(crate) fn select_block(d: &mut DocState, slide: usize, block: usize) {
    d.selection = Selection { shot: d.selection.shot, targets: vec![Target::Block { slide, block }] };
}

// ---------------------------------------------------------------- the runtime and the card

fn runtime(s: &mut Session, _: &Value) -> Result<Value> {
    let mut installed = false;
    s.edit("Prepare for layout editing", |d| {
        installed = d.ensure_runtime()?;
        Ok(())
    })?;
    if installed {
        s.push_request(Request::Reload);
    }
    Ok(json!({ "installed": installed }))
}

fn anchor_class(a: &str) -> Option<&'static str> {
    Some(match a {
        "top-left" | "lt" => "lt",
        "bottom-left" | "lb" => "lb",
        "centre" | "center" | "ct" => "ct",
        "bottom-right" | "rb" => "rb",
        "top-right" | "rt" => "rt",
        "side" => "side",
        "bottom-bar" | "bottom" | "cbot" => "cbot",
        _ => return None,
    })
}

fn card_layout(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = current_slide(s, p, "card.layout")?;
    let anchor = anchor_class(str_of(p, "anchor", "card.layout")?)
        .ok_or_else(|| bad("card.layout", "anchor is top-left, bottom-left, centre, bottom-right, top-right, side or bottom-bar"))?;
    let modifier = match p.get("width").and_then(Value::as_str).unwrap_or("normal") {
        "normal" => "",
        "narrow" => " narrow",
        "small" => " small",
        other => return Err(bad("card.layout", format!("width is normal, narrow or small, not {other}"))),
    };
    // A two-column card stays two columns wherever it is put.
    let columns = s.doc()?.text.as_ref().and_then(|t| t.slides.get(slide)).is_some_and(|sl| sl.layout.split_whitespace().any(|w| w == "cols"));
    let layout = format!("{anchor}{modifier}{}", if columns { " cols" } else { "" });
    // `rt` is a rule the runtime adds, so choosing it needs the runtime.
    edit_cards(s, "Card anchor", anchor == "rt", |d, _| {
        slide_of(d.text_mut()?, slide, "card.layout")?.layout = layout;
        Ok(vec![Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide }))
}

fn card_box(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = current_slide(s, p, "card.box")?;
    let new = match p.get("box") {
        Some(Value::Null) => None,
        Some(Value::Object(m)) => {
            let get = |k: &str| m.get(k).and_then(Value::as_f64);
            let w = get("w");
            if w.is_some_and(|w| !(2.5..=100.0).contains(&w)) {
                return Err(bad("card.box", "the card's width is between 2.5% and 100%"));
            }
            Some(SlideBox { x: get("x").map(round2), y: get("y").map(round2), w: w.map(round2) })
        }
        _ => return Err(bad("card.box", "`box` is {x?, y?, w?} or null")),
    };
    edit_cards(s, "Move card", true, |d, _| {
        slide_of(d.text_mut()?, slide, "card.box")?.box_ = new;
        Ok(vec![Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide }))
}

fn card_notes(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = current_slide(s, p, "card.notes")?;
    let text = str_of(p, "text", "card.notes")?.to_owned();
    edit_cards(s, "Speaker notes", false, |d, _| {
        slide_of(d.text_mut()?, slide, "card.notes")?.notes = Some(text).filter(|t| !t.is_empty());
        // Notes are never shown on the stage.
        Ok(vec![])
    })?;
    Ok(Value::Null)
}

// ---------------------------------------------------------------- blocks

/// Insert `block` into `slide` after the selected block (or at `at`, or last), give it an id,
/// select it. Returns its index.
pub(crate) fn do_insert(d: &mut DocState, slide: usize, at: Option<usize>, mut block: Block, cmd: &str) -> Result<usize> {
    let seed = d.uid ^ (d.revision << 20) ^ ((slide as u64) << 8);
    let selected_here = selected_blocks(d).into_iter().filter(|(sl, _)| *sl == slide).map(|(_, b)| b).max();
    let t = d.text_mut()?;
    block.id = Some(new_id(t, seed));
    let sl = slide_of(t, slide, cmd)?;
    let index = at.unwrap_or_else(|| selected_here.map_or(sl.blocks.len(), |b| b + 1)).min(sl.blocks.len());
    sl.blocks.insert(index, block);
    select_block(d, slide, index);
    Ok(index)
}

fn parse_block(p: &Value, cmd: &str) -> Result<Block> {
    let b = p.get("block").cloned().ok_or_else(|| bad(cmd, "`block` is required"))?;
    let block: Block = serde_json::from_value(b).map_err(|e| bad(cmd, e.to_string()))?;
    if block.kind() == Kind::Unknown {
        return Err(bad(cmd, "a block needs one of tex, img, tag, title, text or html"));
    }
    Ok(block)
}

fn free_box(dm: Dims, w: f64, aspect_h_over_w: f64) -> BlockBox {
    let h_pct = w / 100.0 * dm.w * aspect_h_over_w / dm.h * 100.0;
    BlockBox { x: round2((100.0 - w) / 2.0), y: round2(((100.0 - h_pct) / 2.0).max(2.0)), w: round2(w) }
}

fn insert_block(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = current_slide(s, p, "block.insert")?;
    let mut block = parse_block(p, "block.insert")?;
    let at = p.get("at").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
    if p.get("free").and_then(Value::as_bool).unwrap_or(false) && block.box_.is_none() {
        block.box_ = Some(BlockBox { x: 10.0, y: 10.0, w: 40.0 });
    }
    if let Some(b) = &block.box_ {
        valid_box("block.insert", b.x, b.y, b.w)?;
    }
    let runtime = needs_runtime(&block);
    let mut idx = 0;
    edit_cards(s, "Insert block", runtime, |d, _| {
        idx = do_insert(d, slide, at, block, "block.insert")?;
        Ok(vec![Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide, "block": idx }))
}

fn insert_text(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = str_of(p, "kind", "insert.text")?;
    let block = match kind {
        "tag" => json!({ "tag": "Tag" }),
        "title" => json!({ "title": "Title" }),
        "text" => json!({ "text": "Text" }),
        other => return Err(bad("insert.text", format!("kind is tag, title or text, not {other}"))),
    };
    let free = p.get("free").and_then(Value::as_bool).unwrap_or(false);
    insert_block(s, &json!({ "slide": p.get("slide"), "block": block, "free": free }))
}

fn insert_box(s: &mut Session, p: &Value) -> Result<Value> {
    let id = str_of(p, "kind", "insert.box")?;
    let kind = BoxKind::from_id(id).ok_or_else(|| bad("insert.box", format!("no box kind {id}")))?;
    let free = p.get("free").and_then(Value::as_bool).unwrap_or(false);
    insert_block(s, &json!({ "slide": p.get("slide"), "block": { "html": kind.template() }, "free": free }))
}

fn delete_blocks(s: &mut Session, p: &Value) -> Result<Value> {
    let arr = p.get("targets").and_then(Value::as_array).ok_or_else(|| bad("block.delete", "`targets` is required"))?;
    let mut targets = Vec::new();
    for t in arr {
        targets.push(resolve(s.doc()?, &json!({ "target": t }), "block.delete")?);
    }
    delete_set(s, targets)
}

fn delete_set(s: &mut Session, mut targets: Vec<(usize, usize)>) -> Result<Value> {
    if targets.is_empty() {
        return Err(bad("block.delete", "nothing to delete"));
    }
    targets.sort_unstable();
    targets.dedup();
    let n = targets.len();
    edit_cards(s, if n == 1 { "Delete block" } else { "Delete blocks" }, false, |d, _| remove_blocks(d, &targets))?;
    Ok(json!({ "deleted": n }))
}

/// Targets are sorted and unique. Remove from the end to keep earlier indices valid.
fn remove_blocks(d: &mut DocState, targets: &[(usize, usize)]) -> Result<Vec<Request>> {
    let text = d.text_mut()?;
    for &(slide, block) in targets.iter().rev() {
        text.slides[slide].blocks.remove(block);
    }
    d.selection.targets.clear();
    let mut cards: Vec<_> = targets.iter().map(|&(slide, _)| Request::Card { slide }).collect();
    cards.dedup();
    Ok(cards)
}

fn delete_selected(s: &mut Session, _: &Value) -> Result<Value> {
    let d = s.doc()?;
    let sel = selected_blocks(d);
    let labels: Vec<String> = d.selection.targets.iter().filter_map(|t| if let Target::Label { id } = t { Some(id.clone()) } else { None }).collect();
    // Nothing else (the card, the scene) can be deleted this way: the key does nothing.
    match (sel.is_empty(), labels.is_empty()) {
        (false, true) => return delete_set(s, sel),
        (true, false) => super::scene::delete_labels(s, &labels)?,
        (false, false) => {
            // Blocks and labels caught together go in one undo step.
            edit_cards(s, "Delete", false, |d, _| {
                super::scene::remove_labels(d, &labels)?;
                remove_blocks(d, &sel)
            })?;
            s.push_request(Request::Reload);
        }
        (true, true) => {}
    }
    Ok(Value::Null)
}

fn move_block(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, from) = resolve(s.doc()?, p, "block.move")?;
    let to = p.get("to").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad("block.move", "`to` is the new index"))?;
    let len = s.doc()?.text.as_ref().map_or(0, |t| t.slides[slide].blocks.len());
    if to >= len {
        return Err(bad("block.move", format!("`to` is out of range (0..{len})")));
    }
    if to == from {
        return Ok(json!({ "slide": slide, "block": from }));
    }
    edit_cards(s, "Reorder blocks", false, |d, _| {
        let b = d.text_mut()?.slides[slide].blocks.remove(from);
        d.text_mut()?.slides[slide].blocks.insert(to, b);
        select_block(d, slide, to);
        Ok(vec![Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide, "block": to }))
}

fn block_box(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.box")?;
    let new = match p.get("box") {
        Some(Value::Null) => None,
        Some(Value::Object(m)) => {
            let g = |k: &str| m.get(k).and_then(Value::as_f64).ok_or_else(|| bad("block.box", format!("`box.{k}` is required")));
            Some(valid_box("block.box", g("x")?, g("y")?, g("w")?)?)
        }
        _ => return Err(bad("block.box", "`box` is {x, y, w} or null")),
    };
    edit_cards(s, if new.is_some() { "Place block" } else { "Return block to the card" }, true, |d, _| {
        d.text_mut()?.slides[slide].blocks[block].box_ = new;
        Ok(vec![Request::Block { slide, block }])
    })?;
    Ok(json!({ "slide": slide, "block": block }))
}

/// Several blocks placed at once, in one undo step: what dragging a selection amounts to.
fn block_boxes(s: &mut Session, p: &Value) -> Result<Value> {
    let items = p.get("items").and_then(Value::as_array).ok_or_else(|| bad("block.boxes", "`items` is required"))?;
    let mut placed = Vec::new();
    for item in items {
        let (slide, block) = resolve(s.doc()?, item, "block.boxes")?;
        let g = |k: &str| item["box"].get(k).and_then(Value::as_f64).ok_or_else(|| bad("block.boxes", format!("`box.{k}` is required")));
        placed.push((slide, block, valid_box("block.boxes", g("x")?, g("y")?, g("w")?)?));
    }
    if placed.is_empty() {
        return Ok(Value::Null);
    }
    edit_cards(s, "Move blocks", true, |d, _| {
        let t = d.text_mut()?;
        for (slide, block, at) in &placed {
            t.slides[*slide].blocks[*block].box_ = Some(at.clone());
        }
        Ok(placed.iter().map(|&(slide, block, _)| Request::Block { slide, block }).collect())
    })?;
    Ok(Value::Null)
}

/// Placement and style in one undo step: what a drag or a resize amounts to.
fn block_place(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.place")?;
    let placement = match p.get("box") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::Object(m)) => {
            let g = |k: &str| m.get(k).and_then(Value::as_f64).ok_or_else(|| bad("block.place", format!("`box.{k}` is required")));
            Some(Some(valid_box("block.place", g("x")?, g("y")?, g("w")?)?))
        }
        Some(_) => return Err(bad("block.place", "`box` is {x, y, w} or null")),
    };
    let patch = super::SetUnset::decode(p, "block.place")?;
    if placement.is_none() && patch.is_empty() {
        return Err(bad("block.place", "give `box`, `set` or `unset`"));
    }
    let (set, unset) = (patch.set, patch.unset);
    super::block::edit_block(s, "Move and resize", slide, block, true, |b, dm| {
        if let Some(bx) = placement {
            b.box_ = bx;
        }
        apply_style(b, dm, "block.place", &set, &unset)
    })
}

// ---------------------------------------------------------------- pictures

/// Where a picture goes and how big it starts, from its natural size.
fn picture_block(path: &str, size: Option<(u32, u32)>, alt: &str, free: bool, dm: Dims) -> Block {
    let html = format!("<img class=\"lys-pic\" src=\"{path}\" alt=\"{alt}\">");
    let (w_pct, aspect) = match size {
        Some((w, h)) if w > 0 && h > 0 => ((f64::from(w) / dm.w * 100.0).clamp(5.0, 40.0), f64::from(h) / f64::from(w)),
        _ => (30.0, 0.75),
    };
    Block {
        img: Some(path.to_owned()),
        alt: Some(alt.to_owned()),
        html: Some(html),
        box_: free.then(|| free_box(dm, w_pct, aspect)),
        ..Block::default()
    }
}

/// A page of the deck shown in a frame on a slide, in one undo step. Not a command: what is in an
/// embedded page cannot be edited here, so only the user's own yes adds one. `page` is stored
/// under `name`, or beside it if the deck holds something else there; `None` shows the member as
/// it is.
pub fn embed_page(s: &mut Session, slide: usize, name: &str, page: Option<Vec<u8>>, height: u32) -> Result<String> {
    let height = height.clamp(20, 90);
    let mut member = name.to_owned();
    edit_cards(s, "Embed page", true, |d, _| {
        if let Some(bytes) = page {
            let stem = name.strip_suffix(".html").unwrap_or(name).to_owned();
            let mut n = 1;
            while d.archive.get(&member).is_some_and(|e| e.bytes[..] != bytes[..]) {
                n += 1;
                member = format!("{stem}-{n}.html");
            }
            if !d.archive.contains(&member) {
                d.archive.set(&member, bytes, now_secs())?;
            }
        } else if !d.archive.contains(&member) {
            return Err(bad("embed_page", format!("the deck holds no `{member}`")));
        }
        let html = format!(
            "<div style=\"width:min(86vw,1600px);height:{height}vh;margin:1vh 0 0 calc(50% - min(43vw,800px));overflow:hidden;pointer-events:auto\"><iframe src=\"{}\" style=\"width:100%;height:100%;border:0;display:block;pointer-events:auto\"></iframe></div>",
            member.replace(['"', '<', '>', '&'], "")
        );
        do_insert(d, slide, None, Block { html: Some(html), ..Block::default() }, "embed_page")?;
        Ok(vec![Request::Card { slide }])
    })?;
    Ok(member)
}

/// A picture the deck already holds, placed again without a second copy of its bytes.
fn insert_member(s: &mut Session, p: &Value, member: &str) -> Result<Value> {
    let size = s.doc()?.archive.get(member).map(|e| lythos_model::image_size(&e.bytes));
    let size = size.ok_or_else(|| bad("insert.picture", format!("the deck holds no `{member}`")))?;
    let free = p.get("free").and_then(Value::as_bool).unwrap_or(true);
    let slide = current_slide(s, p, "insert.picture")?;
    let mut out = 0;
    edit_cards(s, "Insert picture", true, |d, dm| {
        let name = member.rsplit('/').next().unwrap_or(member);
        let alt = name.rsplit_once('.').map_or(name, |(a, _)| a).replace(['"', '<', '>', '&'], "");
        out = do_insert(d, slide, None, picture_block(member, size, &alt, free, dm), "insert.picture")?;
        Ok(vec![Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide, "block": out, "member": member }))
}

fn insert_picture(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(member) = p.get("member").and_then(Value::as_str) {
        return insert_member(s, p, member);
    }
    let (bytes, name) = payload(p, "insert.picture")?;
    let ext = lythos_model::image_ext(&bytes).ok_or_else(|| bad("insert.picture", "this is not a PNG, JPEG, GIF or WebP picture"))?;
    let size = lythos_model::image_size(&bytes);
    let as_is = p.get("as_is").and_then(Value::as_bool).unwrap_or(false);
    if !as_is && (bytes.len() > 20 << 20 || size.is_some_and(|(w, h)| w > 8000 || h > 8000)) {
        return Err(bad("insert.picture", "the picture is over 20 MB or 8000 px; shrink it first, or pass `as_is: true` to insert it anyway"));
    }
    let free = p.get("free").and_then(Value::as_bool).unwrap_or(true);
    let slide = current_slide(s, p, "insert.picture")?;
    let mut out = (0, String::new());
    edit_cards(s, "Insert picture", true, |d, dm| {
        let path = lythos_model::media_path(&name, ext, |m| d.archive.contains(m));
        d.archive.set(&path, bytes, now_secs())?;
        let alt = name.rsplit_once('.').map_or(name.as_str(), |(a, _)| a).replace(['"', '<', '>', '&'], "");
        let block = picture_block(&path, size, &alt, free, dm);
        out = (do_insert(d, slide, None, block, "insert.picture")?, path);
        Ok(vec![Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide, "block": out.0, "member": out.1 }))
}

fn img_replace(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.img_replace")?;
    if block_of(s, slide, block)?.kind() != Kind::Img {
        return Err(bad("block.img_replace", "this block is not a picture"));
    }
    let (bytes, name) = payload(p, "block.img_replace")?;
    let ext = lythos_model::image_ext(&bytes).ok_or_else(|| bad("block.img_replace", "this is not a PNG, JPEG, GIF or WebP picture"))?;
    edit_cards(s, "Replace picture", true, |d, _| {
        let path = lythos_model::media_path(&name, ext, |m| d.archive.contains(m));
        d.archive.set(&path, bytes, now_secs())?;
        let b = &mut d.text_mut()?.slides[slide].blocks[block];
        let alt = b.alt.clone().unwrap_or_default();
        b.img = Some(path.clone());
        b.html = Some(format!("<img class=\"lys-pic\" src=\"{path}\" alt=\"{alt}\">"));
        Ok(vec![Request::Block { slide, block }])
    })?;
    Ok(Value::Null)
}

fn img_alt(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.alt")?;
    if block_of(s, slide, block)?.kind() != Kind::Img {
        return Err(bad("block.alt", "this block is not a picture"));
    }
    let text = str_of(p, "text", "block.alt")?.replace(['"', '<', '>', '&'], "");
    edit_cards(s, "Alt text", true, |d, _| {
        let b = &mut d.text_mut()?.slides[slide].blocks[block];
        let path = b.img.clone().unwrap_or_default();
        b.alt = Some(text.clone());
        b.html = Some(format!("<img class=\"lys-pic\" src=\"{path}\" alt=\"{text}\">"));
        Ok(vec![Request::Block { slide, block }])
    })?;
    Ok(Value::Null)
}

// ---------------------------------------------------------------- links

fn insert_link(s: &mut Session, p: &Value) -> Result<Value> {
    let href = str_of(p, "href", "insert.link")?.trim().to_owned();
    let low = href.to_ascii_lowercase();
    if !["http://", "https://", "mailto:"].iter().any(|x| low.starts_with(x)) {
        return Err(bad("insert.link", "a link starts with http://, https:// or mailto:"));
    }
    let (slide, block) = resolve_or_selection(s, p, "insert.link")?;
    if !matches!(block_of(s, slide, block)?.kind(), Kind::Title | Kind::Text) {
        return Err(bad("insert.link", "links go in titles and paragraphs"));
    }
    edit_cards(s, "Link", false, |d, _| {
        let b = &mut d.text_mut()?.slides[slide].blocks[block];
        let html = b.title.clone().or_else(|| b.text.clone()).unwrap_or_default();
        // The normaliser escapes `&` in the attribute; only a quote would end it early.
        let esc = href.replace('"', "%22");
        let linked = lythos_model::normalise_inline(&format!("<a href=\"{esc}\">{html}</a>"));
        if b.title.is_some() {
            b.title = Some(linked)
        } else {
            b.text = Some(linked)
        }
        Ok(vec![Request::Block { slide, block }])
    })?;
    Ok(Value::Null)
}

// ---------------------------------------------------------------- boxes

fn box_set(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "box.set")?;
    let kind = block_of(s, slide, block)?.html.as_deref().and_then(lythos_model::recognise_box);
    if kind.is_none() {
        return Err(bad("box.set", "this block is not one of the deck's boxes"));
    }
    let prop = str_of(p, "prop", "box.set")?;
    let value = p.get("value").cloned().ok_or_else(|| bad("box.set", "`value` is required"))?;
    let key = match prop {
        "fill" => "background",
        "outline" => "border",
        "radius" => "borderRadius",
        "shadow" => "boxShadow",
        "padding" => "padding",
        "outlineWidth" => "border",
        other => return Err(bad("box.set", format!("no box property {other}"))),
    };
    let mut set = Map::new();
    if prop == "outlineWidth" {
        let w = value.as_f64().filter(|w| (0.0..=20.0).contains(w)).ok_or_else(|| bad("box.set", "outline width is 0 to 20 px"))?;
        let colour = block_of(s, slide, block)?
            .style
            .as_ref()
            .and_then(|m| m.get("border"))
            .and_then(|b| b.split_whitespace().last().map(str::to_owned))
            .unwrap_or_else(|| "#8E1F0E".into());
        set.insert(key.into(), json!(format!("{}px solid {colour}", trim_num(w))));
    } else if prop == "outline" {
        let c = value.as_str().ok_or_else(|| bad("box.set", "outline is a colour"))?;
        let w = block_of(s, slide, block)?
            .style
            .as_ref()
            .and_then(|m| m.get("border"))
            .and_then(|b| b.split_whitespace().next().map(str::to_owned))
            .unwrap_or_else(|| "1.5px".into());
        set.insert(key.into(), json!(format!("{w} solid {c}")));
    } else {
        set.insert(key.into(), value);
    }
    super::block::edit_block(s, "Box style", slide, block, true, |b, dm| apply_style(b, dm, "box.set", &set, &[]))
}

fn box_item(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, cmd)?;
    let html = block_of(s, slide, block)?.html.clone().ok_or_else(|| bad(cmd, "this block is not one of the deck's boxes"))?;
    let idx =
        |k: &str| p.get(k).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, format!("`{k}` is an item index")));
    let op = match cmd {
        "box.item_add" => ItemOp::Add,
        "box.item_remove" => ItemOp::Remove(if p.get("index").is_none() { ItemOp::LAST } else { idx("index")? }),
        _ => ItemOp::Move(idx("index")?, idx("to")?),
    };
    let new = lythos_model::edit_items(&html, op).map_err(|e| bad(cmd, e))?;
    super::block::edit_block(s, "Edit box items", slide, block, false, |b, _| {
        b.html = Some(new);
        Ok(())
    })
}

// ---------------------------------------------------------------- clipboard

fn collect_clip(d: &DocState, picks: &[(usize, usize)]) -> BlockClip {
    let mut clip = BlockClip::default();
    for &(sl, b) in picks {
        if let Some(block) = d.block(sl, b) {
            if let Some(img) = &block.img
                && let Some(e) = d.archive.get(img)
                && !clip.media.iter().any(|(p, _)| p == img)
            {
                clip.media.push((img.clone(), e.bytes.to_vec()));
            }
            clip.blocks.push(block.clone());
        }
    }
    clip
}

fn copy(s: &mut Session, _: &Value) -> Result<Value> {
    let picks = selected_blocks(s.doc()?);
    if picks.is_empty() {
        return Err(bad("edit.copy", "nothing selected"));
    }
    let d = s.doc_mut()?;
    d.sync_models()?;
    let clip = collect_clip(d, &picks);
    let text = clip.to_text();
    s.clipboard = Some(clip);
    Ok(json!({ "text": text }))
}

fn cut(s: &mut Session, _: &Value) -> Result<Value> {
    let out = copy(s, &Value::Null)?;
    delete_selected(s, &Value::Null)?;
    Ok(out)
}

/// Bring a clipped block into a deck: new id, and its picture stored if the deck lacks it.
pub(crate) fn adopt(d: &mut DocState, mut b: Block, media: &[(String, Vec<u8>)], seed: u64) -> Result<Block> {
    if let Some(img) = b.img.clone() {
        let bytes = media.iter().find(|(p, _)| *p == img).map(|(_, b)| b.clone());
        let have = d.archive.get(&img).map(|e| e.bytes.to_vec());
        let path = match (have, bytes) {
            (Some(h), Some(c)) if h != c => {
                let ext = lythos_model::image_ext(&c).unwrap_or("png");
                let np = lythos_model::media_path(&img, ext, |m| d.archive.contains(m));
                d.archive.set(&np, c, now_secs())?;
                np
            }
            (None, Some(c)) => {
                d.archive.set(&img, c, now_secs())?;
                img.clone()
            }
            _ => img.clone(),
        };
        if path != img {
            b.html = b.html.map(|h| h.replace(&img, &path));
        }
        b.img = Some(path);
    }
    b.id = Some(new_id(d.text_mut()?, seed));
    Ok(b)
}

fn paste(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = match p.get("text").and_then(Value::as_str) {
        Some(t) => BlockClip::from_text(t).ok_or_else(|| bad("edit.paste", "the text is not blocks copied from Lythos"))?,
        None => s.clipboard.clone().ok_or_else(|| bad("edit.paste", "nothing to paste"))?,
    };
    if clip.blocks.is_empty() {
        return Err(bad("edit.paste", "nothing to paste"));
    }
    let slide = current_slide(s, p, "edit.paste")?;
    let runtime = clip.blocks.iter().any(needs_runtime);
    let mut count = 0;
    edit_cards(s, "Paste", runtime, |d, _| {
        let mut last = None;
        for (i, b) in clip.blocks.iter().cloned().enumerate() {
            let seed = d.uid ^ (d.revision << 20) ^ (i as u64) << 4;
            let mut b = adopt(d, b, &clip.media, seed)?;
            // A pasted free block lands 16 stage pixels down and right so it does not hide the original.
            if let Some(bx) = &mut b.box_ {
                bx.x = round2(bx.x + 1.0);
                bx.y = round2(bx.y + 1.78);
            }
            last = Some(do_insert(d, slide, None, b, "edit.paste")?);
            count += 1;
        }
        if let Some(l) = last {
            select_block(d, slide, l);
        }
        Ok(vec![Request::Card { slide }])
    })?;
    Ok(json!({ "pasted": count }))
}

fn duplicate(s: &mut Session, _: &Value) -> Result<Value> {
    let picks = selected_blocks(s.doc()?);
    if picks.is_empty() {
        return Err(bad("edit.duplicate", "nothing selected"));
    }
    let d = s.doc_mut()?;
    d.sync_models()?;
    let clip = collect_clip(d, &picks);
    let slide = picks[0].0;
    let runtime = clip.blocks.iter().any(needs_runtime);
    edit_cards(s, "Duplicate", runtime, |d, _| {
        let mut last = None;
        let first = picks.iter().map(|(_, b)| *b).max().map_or(0, |b| b + 1);
        for (i, b) in clip.blocks.iter().cloned().enumerate() {
            let at = first + i;
            let seed = d.uid ^ (d.revision << 20) ^ (i as u64) << 4;
            let mut b = adopt(d, b, &clip.media, seed)?;
            if let Some(bx) = &mut b.box_ {
                bx.x = round2(bx.x + 1.0);
                bx.y = round2(bx.y + 1.78);
            }
            last = Some(do_insert(d, slide, Some(at), b, "edit.duplicate")?);
        }
        if let Some(l) = last {
            select_block(d, slide, l);
        }
        Ok(vec![Request::Card { slide }])
    })?;
    Ok(Value::Null)
}

fn select_all(s: &mut Session, _: &Value) -> Result<Value> {
    let d = s.doc_mut()?;
    let slide = d
        .live
        .shots
        .get(d.live.cur)
        .map(|sh| sh.card)
        .or_else(|| d.selection.targets.iter().find_map(|t| if let Target::Block { slide, .. } = t { Some(*slide) } else { None }));
    let Some(slide) = slide else { return Err(bad("edit.select_all", "no card is showing")) };
    let n = d.slide(slide).map_or(0, |sl| sl.blocks.len());
    d.selection.targets = (0..n).map(|block| Target::Block { slide, block }).collect();
    Ok(json!({ "selected": n }))
}

// ---------------------------------------------------------------- fonts

const FONT_OPEN: &str = "/* lythos-fonts */";
const FONT_CLOSE: &str = "/* /lythos-fonts */";

/// Design > Add Font: the file goes under `fonts/`, one `@font-face` rule is added to `fonts.css`
/// between Lythos's markers, and the page reloads so the family is there to use.
fn font_add(s: &mut Session, p: &Value) -> Result<Value> {
    let (bytes, name) = payload(p, "font.add")?;
    let (stem, ext) = name.rsplit_once('.').map_or((name.as_str(), ""), |(a, b)| (a, b));
    let (ext, format, magic): (&str, &str, &[&[u8]]) = match ext.to_ascii_lowercase().as_str() {
        "woff2" => ("woff2", "woff2", &[b"wOF2"]),
        "woff" => ("woff", "woff", &[b"wOFF"]),
        "ttf" => ("ttf", "truetype", &[&[0, 1, 0, 0], b"true"]),
        "otf" => ("otf", "opentype", &[b"OTTO"]),
        _ => return Err(bad("font.add", "a font file is woff2, woff, ttf or otf")),
    };
    if !magic.iter().any(|m| bytes.starts_with(m)) {
        return Err(bad("font.add", format!("{name} is not a valid .{ext} font file")));
    }
    let clean = |t: &str| t.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ')).collect::<String>().trim().to_owned();
    let family = p.get("family").and_then(Value::as_str).map(clean).filter(|f| !f.is_empty()).unwrap_or_else(|| clean(stem));
    if family.is_empty() {
        return Err(bad("font.add", "the font needs a family name"));
    }
    let file: String = format!("{}.{ext}", clean(stem).replace(' ', "-"));
    let mut member = String::new();
    s.edit("Add font", |d| {
        member = format!("fonts/{file}");
        let mut n = 1;
        while d.archive.contains(&member) {
            n += 1;
            member = format!("fonts/{}-{n}.{ext}", file.trim_end_matches(&format!(".{ext}")));
        }
        d.archive.set(&member, bytes.clone(), now_secs())?;
        let rule = format!("@font-face{{font-family:'{family}';src:url('{member}') format('{format}');}}");
        let css = d.archive.get("fonts.css").map(|e| String::from_utf8_lossy(&e.bytes).into_owned()).unwrap_or_default();
        let css = match (css.find(FONT_OPEN), css.find(FONT_CLOSE)) {
            (Some(_), Some(close)) => format!("{}{rule}\n{}", &css[..close], &css[close..]),
            _ => format!("{css}{}{FONT_OPEN}\n{rule}\n{FONT_CLOSE}\n", if css.is_empty() || css.ends_with('\n') { "" } else { "\n" }),
        };
        d.archive.set("fonts.css", css.into_bytes(), now_secs())?;
        // The page has to ask for the stylesheet.
        let html = d.archive.get("index.html").map(|e| String::from_utf8_lossy(&e.bytes).into_owned()).unwrap_or_default();
        if !html.contains("fonts.css")
            && let Some(at) = html.find("</head>")
        {
            let linked = format!("{}<link rel=\"stylesheet\" href=\"fonts.css\">\n{}", &html[..at], &html[at..]);
            d.archive.set("index.html", linked.into_bytes(), now_secs())?;
        }
        Ok(())
    })?;
    s.push_request(Request::Reload);
    Ok(json!({ "family": family, "member": member }))
}
