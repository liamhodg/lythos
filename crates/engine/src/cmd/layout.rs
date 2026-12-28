use std::ops::RangeInclusive;

use lythos_model::{Block, BlockBox, BoxKind, DeckText, ItemOp, Kind, Slide, SlideBox};
use serde_json::{Map, Value, json};

use super::block::{apply_style, block_of, new_id, resolve, resolve_or_selection, trim_num};
use super::typed::TypedCommand;
use super::{CommandSpec, bad, cmd, schema, typed};
use super::{optional, required, str_of};
use crate::{BlockClip, DocState, Request, Result, Selection, Session, StageDimensions, Target, now_secs};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd("deck.runtime", "Prepare for Layout Editing", &["File", "Info"], schema::empty, runtime),
        cmd("card.layout", "Card Anchor", &["Home", "Shots"], card_layout_schema, card_layout),
        cmd("card.box", "Move Card", &["Arrange"], card_box_schema, card_box),
        cmd("card.notes", "Speaker Notes", &["Slide Show"], card_notes_schema, card_notes),
        typed::<InsertBlock>("Insert Block", &["Insert"]),
        cmd("block.delete", "Delete", &["Home"], block_delete_schema, delete_blocks).shortcut("Delete"),
        cmd("block.move", "Move Block", &["Arrange"], block_move_schema, move_block),
        cmd("block.boxes", "Move Blocks", &["Home"], block_boxes_schema, block_boxes),
        cmd("block.box", "Place Freely", &["Arrange"], block_box_schema, block_box),
        cmd("block.place", "Place and Size Block", &["Arrange"], block_place_schema, block_place),
        cmd("insert.text", "Insert Text", &["Insert", "Text"], insert_text_schema, insert_text),
        cmd("insert.picture", "Insert Picture", &["Insert", "Media"], insert_picture_schema, insert_picture),
        cmd("block.alt", "Alt Text", &["Picture Format"], block_alt_schema, img_alt),
        cmd("block.img_replace", "Replace Picture", &["Picture Format"], block_img_replace_schema, img_replace),
        cmd("insert.box", "Insert Box", &["Insert", "Boxes"], insert_box_schema, insert_box),
        cmd("font.add", "Add Font", &["Design", "Fonts"], font_add_schema, font_add),
        cmd("insert.link", "Link", &["Insert", "Links"], insert_link_schema, insert_link).shortcut("Cmd+K"),
        cmd("box.set", "Box Style", &["Box Format"], box_set_schema, box_set),
        cmd(
            "box.item_add",
            "Add Item",
            &["Box Format"],
            || schema::targeted(true, json!({}), &[], json!({})),
            |s, p| box_item(s, p, "box.item_add"),
        ),
        cmd("box.item_remove", "Remove Item", &["Box Format"], box_item_remove_schema, |s, p| {
            box_item(s, p, "box.item_remove")
        }),
        cmd("box.item_move", "Move Item", &["Box Format"], box_item_move_schema, |s, p| {
            box_item(s, p, "box.item_move")
        }),
        cmd("edit.delete", "Delete", &["Home"], schema::empty, delete_selected),
        cmd("edit.duplicate", "Duplicate", &["Home"], schema::empty, duplicate).shortcut("Cmd+D"),
        cmd("edit.copy", "Copy", &["Home", "Clipboard"], schema::empty, |s, _| copy_blocks(s, false))
            .shortcut("Cmd+C")
            .noundo(),
        cmd("edit.cut", "Cut", &["Home", "Clipboard"], schema::empty, |s, _| copy_blocks(s, true))
            .shortcut("Cmd+X"),
        cmd("edit.paste", "Paste", &["Home", "Clipboard"], edit_paste_schema, paste).shortcut("Cmd+V"),
        cmd("edit.select_all", "Select All", &["Home"], schema::empty, select_all).shortcut("Cmd+A").noundo(),
    ]
}

/// Canonical command name, CSS class and menu label.
pub const CARD_ANCHORS: [(&str, &str, &str); 7] = [
    ("top-left", "lt", "Top left"),
    ("bottom-left", "lb", "Bottom left"),
    ("centre", "ct", "Centre"),
    ("bottom-right", "rb", "Bottom right"),
    ("top-right", "rt", "Top right"),
    ("side", "side", "Side"),
    ("bottom-bar", "cbot", "Bottom bar"),
];

fn card_layout_schema() -> Value {
    let anchors = CARD_ANCHORS.map(|(name, _, _)| name);
    schema::obj(
        json!({ "slide": schema::index(), "anchor": { "enum": anchors }, "width": { "enum": ["normal", "narrow", "small"] } }),
        &["anchor"],
        json!([{ "anchor": "top-left" }]),
    )
}

fn card_box_schema() -> Value {
    let slide_box = schema::obj(
        json!({ "x": schema::num(), "y": schema::num(), "w": schema::range(WIDTH_PERCENT) }),
        &[],
        Value::Null,
    );
    schema::obj(
        json!({ "slide": schema::index(), "box": { "oneOf": [slide_box, { "type": "null" }] } }),
        &["box"],
        json!([{ "box": { "x": 4, "y": 6, "w": 40 } }]),
    )
}

fn card_notes_schema() -> Value {
    schema::obj(
        json!({ "slide": schema::index(), "text": schema::str_() }),
        &["text"],
        json!([{ "text": "Speak slowly" }]),
    )
}

fn block_delete_schema() -> Value {
    schema::obj(
        json!({ "targets": { "type": "array", "minItems": 1, "items": schema::target() } }),
        &["targets"],
        json!([{ "targets": [{ "slide": 0, "block": 0 }] }]),
    )
}

fn block_move_schema() -> Value {
    schema::targeted(true, json!({ "to": schema::index() }), &["to"], json!({ "to": 1 }))
}

fn placement_box_schema() -> Value {
    schema::obj(
        json!({ "x": schema::range(POSITION_PERCENT), "y": schema::range(POSITION_PERCENT), "w": schema::range(WIDTH_PERCENT) }),
        &["x", "y", "w"],
        Value::Null,
    )
}

fn block_boxes_schema() -> Value {
    let item = schema::obj(
        json!({ "target": schema::target(), "box": placement_box_schema() }),
        &["target", "box"],
        Value::Null,
    );
    schema::obj(
        json!({ "items": { "type": "array", "items": item } }),
        &["items"],
        json!([{ "items": [{ "target": { "slide": 0, "block": 0 }, "box": { "x": 10, "y": 10, "w": 30 } }] }]),
    )
}

fn block_box_schema() -> Value {
    let box_opt = json!({ "oneOf": [placement_box_schema(), { "type": "null" }] });
    schema::targeted(true, json!({ "box": box_opt }), &["box"], json!({ "box": { "x": 10, "y": 10, "w": 30 } }))
}

fn block_place_schema() -> Value {
    let box_opt = json!({ "oneOf": [placement_box_schema(), { "type": "null" }] });
    let mut s =
        schema::targeted(true, json!({ "box": box_opt }), &[], json!({ "box": { "x": 10, "y": 10, "w": 30 } }));
    schema::add_style_patch(&mut s);
    schema::with_all_of(
        s,
        json!([{ "anyOf": [
            { "required": ["box"] },
            { "required": ["set"], "properties": { "set": { "minProperties": 1 } } },
            { "required": ["unset"], "properties": { "unset": { "minItems": 1 } } }
        ] }]),
    )
}

fn insert_text_schema() -> Value {
    schema::obj(
        json!({ "slide": schema::index(), "kind": { "enum": ["tag", "title", "text"] }, "free": schema::bool_() }),
        &["kind"],
        json!([{ "kind": "text" }]),
    )
}

fn insert_picture_schema() -> Value {
    let s = schema::obj(
        json!({
            "slide": schema::index(), "from": schema::str_(), "base64": schema::str_(),
            "member": schema::str_(), "name": schema::str_(),
            "free": { "type": "boolean", "default": true }, "as_is": schema::bool_()
        }),
        &[],
        json!([{ "member": "media/plot.png" }]),
    );
    schema::with_any_of(
        s,
        json!([{ "required": ["from"] }, { "required": ["base64"] }, { "required": ["member"] }]),
    )
}

fn block_alt_schema() -> Value {
    schema::targeted(true, json!({ "text": schema::str_() }), &["text"], json!({ "text": "Diagram" }))
}

fn block_img_replace_schema() -> Value {
    let s = schema::targeted(
        true,
        json!({ "from": schema::str_(), "base64": schema::str_(), "name": schema::str_() }),
        &[],
        json!({ "from": "figure.png" }),
    );
    schema::with_all_of(s, json!([{ "anyOf": [{ "required": ["from"] }, { "required": ["base64"] }] }]))
}

fn insert_box_schema() -> Value {
    let kinds = ["thmb", "box", "stats", "nums", "feat", "xg", "papers", "tbl", "code", "dl", "leg", "venue"];
    schema::obj(
        json!({ "slide": schema::index(), "free": schema::bool_(), "kind": { "enum": kinds } }),
        &["kind"],
        json!([{ "kind": "box" }]),
    )
}

fn font_add_schema() -> Value {
    let s = schema::obj(
        json!({ "from": schema::str_(), "base64": schema::str_(), "name": schema::str_(), "family": schema::str_() }),
        &[],
        json!([{ "from": "Inter.woff2" }]),
    );
    schema::with_any_of(s, json!([{ "required": ["from"] }, { "required": ["base64"] }]))
}

fn insert_link_schema() -> Value {
    schema::targeted(
        false,
        json!({ "href": { "type": "string", "pattern": "^(https?://|mailto:)" } }),
        &["href"],
        json!({ "href": "https://example.com" }),
    )
}

fn box_set_schema() -> Value {
    let s = schema::targeted(
        true,
        json!({
            "prop": { "enum": ["fill", "outline", "outlineWidth", "radius", "shadow", "padding"] },
            "value": { "type": ["string", "number"] }
        }),
        &["prop", "value"],
        json!({ "prop": "radius", "value": 12 }),
    );
    schema::with_all_of(
        s,
        json!([
            { "if": { "properties": { "prop": { "const": "outlineWidth" } } }, "then": { "properties": { "value": schema::range(0.0..=20.0) } } },
            { "if": { "properties": { "prop": { "const": "outline" } } }, "then": { "properties": { "value": schema::str_() } } }
        ]),
    )
}

fn box_item_remove_schema() -> Value {
    schema::targeted(true, json!({ "index": schema::index() }), &[], json!({}))
}

fn box_item_move_schema() -> Value {
    schema::targeted(
        true,
        json!({ "index": schema::index(), "to": schema::index() }),
        &["index", "to"],
        json!({ "index": 0, "to": 1 }),
    )
}

fn edit_paste_schema() -> Value {
    schema::obj(json!({ "text": schema::str_() }), &[], json!([{}]))
}

pub(crate) fn current_slide(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    resolve_slide(s, optional(p, "slide", cmd)?, cmd)
}

pub(super) fn resolve_slide(s: &Session, slide: Option<usize>, cmd: &str) -> Result<usize> {
    if let Some(slide) = slide {
        return Ok(slide);
    }
    let d = s.doc()?;
    d.live
        .current()
        .map(|sh| sh.card)
        .ok_or_else(|| bad(cmd, "give `slide` (the stage has not reported its shots yet)"))
}

pub(crate) fn slide_of<'a>(t: &'a mut DeckText, i: usize, cmd: &str) -> Result<&'a mut Slide> {
    let n = t.slides.len();
    t.slides.get_mut(i).ok_or_else(|| bad(cmd, format!("no slide {i} (the deck has {n})")))
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub const POSITION_PERCENT: RangeInclusive<f64> = -50.0..=150.0;
pub const WIDTH_PERCENT: RangeInclusive<f64> = 2.5..=100.0;

impl StageDimensions {
    /// Convert a stage rectangle to a placement, keeping drags within the command limits.
    pub fn placement(self, r: crate::Rect) -> BlockBox {
        let percent = |value: f64, total: f64, bounds: RangeInclusive<f64>| {
            let v = value / total * 100.0;
            (if v.is_nan() { 0.0 } else { v }).clamp(*bounds.start(), *bounds.end())
        };
        BlockBox::new(
            percent(r.x, self.w, POSITION_PERCENT),
            percent(r.y, self.h, POSITION_PERCENT),
            percent(r.w, self.w, WIDTH_PERCENT),
        )
    }
}

fn valid_box(cmd: &str, x: f64, y: f64, w: f64) -> Result<BlockBox> {
    if ![x, y, w].iter().all(|v| v.is_finite()) {
        return Err(bad(cmd, "a placement needs numbers"));
    }
    if !WIDTH_PERCENT.contains(&w) {
        return Err(bad(cmd, "a placed block is between 2.5% and 100% of the stage wide (40 px at least)"));
    }
    if !POSITION_PERCENT.contains(&x) || !POSITION_PERCENT.contains(&y) {
        return Err(bad(cmd, "a block cannot be placed that far off the stage"));
    }
    Ok(BlockBox::new(round2(x), round2(y), round2(w)))
}

pub(crate) fn needs_runtime(b: &Block) -> bool {
    b.style.is_some()
        || b.box_.is_some()
        || b.cls.is_some()
        || b.hidden.is_some()
        || matches!(b.kind(), Kind::Tex | Kind::Img)
}

fn payload(p: &Value, cmd: &str) -> Result<(Vec<u8>, String)> {
    let bytes = super::file::payload(p, cmd)?.ok_or_else(|| bad(cmd, "give `from` (a path) or `base64`"))?;
    let name = p
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| p.get("from")?.as_str()?.rsplit(['/', '\\']).next())
        .unwrap_or("picture");
    Ok((bytes, name.to_owned()))
}

pub(crate) fn selected_blocks(d: &DocState) -> Vec<(usize, usize)> {
    // The deck may have changed under the selection.
    let mut v: Vec<_> = d.selection.blocks().filter(|&(slide, block)| d.block(slide, block).is_some()).collect();
    v.sort_unstable();
    v.dedup();
    v
}

pub(crate) fn select_block(d: &mut DocState, slide: usize, block: usize) {
    d.selection = Selection { shot: d.selection.shot, targets: vec![Target::Block { slide, block }] };
}

fn runtime(s: &mut Session, _: &Value) -> Result<Value> {
    let installed = s.edit("Prepare for layout editing", |d| d.install_runtime(true))?;
    if installed {
        s.push_request(Request::Reload);
    }
    Ok(json!({ "installed": installed }))
}

pub fn card_anchor(value: &str) -> Option<(&'static str, &'static str)> {
    let value = match value {
        "center" => "centre",
        "bottom" | "bar" => "bottom-bar",
        other => other,
    };
    CARD_ANCHORS
        .into_iter()
        .find(|(id, class, _)| value == *id || value == *class)
        .map(|(id, class, _)| (id, class))
}

fn card_layout(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = current_slide(s, p, "card.layout")?;
    let (_, anchor) = card_anchor(str_of(p, "anchor", "card.layout")?).ok_or_else(|| {
        bad("card.layout", "anchor is top-left, bottom-left, centre, bottom-right, top-right, side or bottom-bar")
    })?;
    let modifier = match optional(p, "width", "card.layout")?.unwrap_or("normal") {
        "normal" => "",
        "narrow" => " narrow",
        "small" => " small",
        other => {
            return Err(bad("card.layout", format!("width is normal, narrow or small, not {other}")));
        }
    };
    // A two-column card stays two columns wherever it is put.
    let columns = s.doc()?.slide(slide).is_some_and(|sl| sl.layout.split_whitespace().any(|w| w == "cols"));
    let layout = format!("{anchor}{modifier}{}", if columns { " cols" } else { "" });
    // `rt` is a rule the runtime adds, so choosing it needs the runtime.
    s.edit_cards("Card anchor", anchor == "rt", |d| {
        slide_of(d.text_mut()?, slide, "card.layout")?.layout = layout;
        Ok([Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide }))
}

fn card_box(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = current_slide(s, p, "card.box")?;
    let new = match p.get("box") {
        Some(Value::Null) => None,
        Some(b @ Value::Object(_)) => {
            let get = |k: &str| optional::<f64>(b, k, "card.box");
            let w = get("w")?;
            if w.is_some_and(|w| !WIDTH_PERCENT.contains(&w)) {
                return Err(bad("card.box", "the card's width is between 2.5% and 100%"));
            }
            Some((get("x")?.map(round2), get("y")?.map(round2), w.map(round2)))
        }
        _ => return Err(bad("card.box", "`box` is {x?, y?, w?} or null")),
    };
    s.edit_cards("Move card", true, |d| {
        let card = slide_of(d.text_mut()?, slide, "card.box")?;
        card.box_ = new.map(|(x, y, w)| SlideBox { x, y, w, ..card.box_.take().unwrap_or_default() });
        Ok([Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide }))
}

fn card_notes(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = current_slide(s, p, "card.notes")?;
    let text = str_of(p, "text", "card.notes")?.to_owned();
    s.edit_cards("Speaker notes", false, |d| {
        slide_of(d.text_mut()?, slide, "card.notes")?.notes = Some(text).filter(|t| !t.is_empty());
        Ok([])
    })?;
    Ok(Value::Null)
}

pub(crate) fn do_insert(
    d: &mut DocState,
    slide: usize,
    at: Option<usize>,
    mut block: Block,
    cmd: &str,
) -> Result<usize> {
    let seed = d.id_seed() ^ ((slide as u64) << 8);
    let selected_here = selected_blocks(d).into_iter().filter(|(sl, _)| *sl == slide).map(|(_, b)| b).max();
    let t = d.text_mut()?;
    block.id = Some(new_id(t, seed));
    let sl = slide_of(t, slide, cmd)?;
    let index = at.unwrap_or_else(|| selected_here.map_or(sl.blocks.len(), |b| b + 1)).min(sl.blocks.len());
    sl.blocks.insert(index, block);
    select_block(d, slide, index);
    Ok(index)
}

fn free_box(dm: StageDimensions, w: f64, aspect_h_over_w: f64) -> BlockBox {
    let h_pct = w / 100.0 * dm.w * aspect_h_over_w / dm.h * 100.0;
    BlockBox::new(round2((100.0 - w) / 2.0), round2(((100.0 - h_pct) / 2.0).max(2.0)), round2(w))
}

#[derive(Clone, Debug)]
pub struct InsertBlock {
    pub slide: Option<usize>,
    pub at: Option<usize>,
    pub block: Block,
    pub free: bool,
}

impl TypedCommand for InsertBlock {
    const ID: &'static str = "block.insert";

    fn decode(p: &Value) -> Result<Self> {
        let slide = optional(p, "slide", Self::ID)?;
        let at = optional(p, "at", Self::ID)?;
        let block = required(p, "block", Self::ID)?;
        let free = optional(p, "free", Self::ID)?.unwrap_or(false);
        Ok(Self { slide, at, block, free })
    }

    fn schema() -> Value {
        let block_obj = schema::with_any_of(
            json!({ "type": "object" }),
            json!([{ "required": ["tag"] }, { "required": ["title"] }, { "required": ["text"] }, { "required": ["html"] }, { "required": ["tex"] }, { "required": ["img"] }]),
        );
        schema::obj(
            json!({ "slide": schema::index(), "at": schema::index(), "block": block_obj, "free": schema::bool_() }),
            &["block"],
            json!([{ "block": { "text": "New paragraph" } }]),
        )
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        let Self { slide, at, mut block, free } = self;
        let slide = resolve_slide(s, slide, Self::ID)?;
        if block.kind() == Kind::Unknown {
            return Err(bad(Self::ID, "a block needs one of tex, img, tag, title, text or html"));
        }
        if free && block.box_.is_none() {
            block.box_ = Some(BlockBox::new(10.0, 10.0, 40.0));
        }
        if let Some(b) = &block.box_ {
            valid_box(Self::ID, b.x, b.y, b.w)?;
        }
        let runtime = needs_runtime(&block);
        let mut idx = 0;
        s.edit_cards("Insert block", runtime, |d| {
            idx = do_insert(d, slide, at, block, Self::ID)?;
            Ok([Request::Card { slide }])
        })?;
        Ok(json!({ "slide": slide, "block": idx }))
    }
}

fn insert_text(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = optional(p, "slide", "insert.text")?;
    let kind = str_of(p, "kind", "insert.text")?;
    let block = match kind {
        "tag" => Block { tag: Some("Tag".into()), ..Default::default() },
        "title" => Block { title: Some("Title".into()), ..Default::default() },
        "text" => Block { text: Some("Text".into()), ..Default::default() },
        other => return Err(bad("insert.text", format!("kind is tag, title or text, not {other}"))),
    };
    let free = optional(p, "free", "insert.text")?.unwrap_or(false);
    InsertBlock { slide, at: None, block, free }.run(s)
}

fn insert_box(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = optional(p, "slide", "insert.box")?;
    let id = str_of(p, "kind", "insert.box")?;
    let kind = BoxKind::from_id(id).ok_or_else(|| bad("insert.box", format!("no box kind {id}")))?;
    let free = optional(p, "free", "insert.box")?.unwrap_or(false);
    InsertBlock { slide, at: None, block: Block { html: Some(kind.template()), ..Default::default() }, free }
        .run(s)
}

fn delete_blocks(session: &mut Session, params: &Value) -> Result<Value> {
    let raw_targets = params
        .get("targets")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("block.delete", "`targets` is required"))?;
    let mut targets = Vec::with_capacity(raw_targets.len());
    for raw in raw_targets {
        targets.push(resolve(session.doc()?, &json!({ "target": raw }), "block.delete")?);
    }
    delete_set(session, targets)
}

fn delete_set(session: &mut Session, mut targets: Vec<(usize, usize)>) -> Result<Value> {
    if targets.is_empty() {
        return Err(bad("block.delete", "nothing to delete"));
    }
    targets.sort_unstable();
    targets.dedup();
    let count = targets.len();
    let label = if count == 1 { "Delete block" } else { "Delete blocks" };
    session.edit_cards(label, false, |doc| remove_blocks(doc, &targets))?;
    Ok(json!({ "deleted": count }))
}

/// Targets are sorted and unique. Remove from the end to keep earlier indices valid.
fn remove_blocks(doc: &mut DocState, targets: &[(usize, usize)]) -> Result<Vec<Request>> {
    let text = doc.text_mut()?;
    for &(slide, block) in targets.iter().rev() {
        text.slides[slide].blocks.remove(block);
    }
    doc.selection.targets.clear();
    let mut cards: Vec<_> = targets.iter().map(|&(slide, _)| Request::Card { slide }).collect();
    cards.dedup();
    Ok(cards)
}

fn delete_selected(session: &mut Session, _: &Value) -> Result<Value> {
    let doc = session.doc()?;
    let blocks = selected_blocks(doc);
    let labels: Vec<String> = doc
        .selection
        .targets
        .iter()
        .filter_map(|target| match target {
            Target::Label { id } => Some(id.clone()),
            _ => None,
        })
        .collect();
    match (blocks.is_empty(), labels.is_empty()) {
        (false, true) => return delete_set(session, blocks),
        (true, false) => super::scene::delete_labels(session, &labels)?,
        (false, false) => {
            session.edit_cards("Delete", false, |doc| {
                super::scene::remove_labels(doc, &labels)?;
                remove_blocks(doc, &blocks)
            })?;
            session.push_request(Request::Reload);
        }
        (true, true) => {}
    }
    Ok(Value::Null)
}

fn move_block(session: &mut Session, params: &Value) -> Result<Value> {
    let (slide, from) = resolve(session.doc()?, params, "block.move")?;
    let to = required(params, "to", "block.move")?;
    let block_count = session.doc()?.text.as_ref().map_or(0, |text| text.slides[slide].blocks.len());
    if to >= block_count {
        return Err(bad("block.move", format!("`to` is out of range (0..{block_count})")));
    }
    if to == from {
        return Ok(json!({ "slide": slide, "block": from }));
    }
    session.edit_cards("Reorder blocks", false, |doc| {
        let blocks = &mut doc.text_mut()?.slides[slide].blocks;
        let moved = blocks.remove(from);
        blocks.insert(to, moved);
        select_block(doc, slide, to);
        Ok([Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide, "block": to }))
}

fn decode_box(cmd: &str, value: &Value) -> Result<BlockBox> {
    let get =
        |k: &str| value.get(k).and_then(Value::as_f64).ok_or_else(|| bad(cmd, format!("`box.{k}` is required")));
    valid_box(cmd, get("x")?, get("y")?, get("w")?)
}

fn block_box(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.box")?;
    let new = match p.get("box") {
        Some(Value::Null) => None,
        Some(v @ Value::Object(_)) => Some(decode_box("block.box", v)?),
        _ => return Err(bad("block.box", "`box` is {x, y, w} or null")),
    };
    s.edit_cards(if new.is_some() { "Place block" } else { "Return block to the card" }, true, |d| {
        d.text_mut()?.slides[slide].blocks[block].place(new);
        Ok([Request::Block { slide, block }])
    })?;
    Ok(json!({ "slide": slide, "block": block }))
}

fn block_boxes(s: &mut Session, p: &Value) -> Result<Value> {
    let items =
        p.get("items").and_then(Value::as_array).ok_or_else(|| bad("block.boxes", "`items` is required"))?;
    let mut placed = Vec::new();
    for item in items {
        let (slide, block) = resolve(s.doc()?, item, "block.boxes")?;
        placed.push((slide, block, decode_box("block.boxes", &item["box"])?));
    }
    if placed.is_empty() {
        return Ok(Value::Null);
    }
    s.edit_cards("Move blocks", true, |d| {
        let t = d.text_mut()?;
        for (slide, block, at) in &placed {
            t.slides[*slide].blocks[*block].place(Some(at.clone()));
        }
        Ok(placed.into_iter().map(|(slide, block, _)| Request::Block { slide, block }))
    })?;
    Ok(Value::Null)
}

fn block_place(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.place")?;
    let placement = match p.get("box") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v @ Value::Object(_)) => Some(Some(decode_box("block.place", v)?)),
        Some(_) => return Err(bad("block.place", "`box` is {x, y, w} or null")),
    };
    let patch = super::SetUnset::decode(p, "block.place")?;
    if placement.is_none() && patch.is_empty() {
        return Err(bad("block.place", "give `box`, `set` or `unset`"));
    }
    super::block::edit_block(s, "Move and resize", slide, block, true, |b, dm| {
        if let Some(bx) = placement {
            b.place(bx);
        }
        apply_style(b, dm, "block.place", &patch.set, &patch.unset)
    })
}

fn picture_block(path: &str, size: Option<(u32, u32)>, alt: &str, free: bool, dm: StageDimensions) -> Block {
    let html = format!("<img class=\"lys-pic\" src=\"{path}\" alt=\"{alt}\">");
    let (w_pct, aspect) = match size {
        Some((w, h)) if w > 0 && h > 0 => {
            ((f64::from(w) / dm.w * 100.0).clamp(5.0, 40.0), f64::from(h) / f64::from(w))
        }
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

/// Embedded pages cannot be edited here, so adding one requires user confirmation.
pub fn embed_page(
    s: &mut Session,
    slide: usize,
    name: &str,
    page: Option<Vec<u8>>,
    height: u32,
) -> Result<String> {
    let height = height.clamp(20, 90);
    let mut member = name.to_owned();
    s.edit_cards("Embed page", true, |d| {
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
        Ok([Request::Card { slide }])
    })?;
    Ok(member)
}

fn insert_member(s: &mut Session, p: &Value, member: &str) -> Result<Value> {
    let size = s.doc()?.archive.get(member).map(|e| lythos_model::image_size(&e.bytes));
    let size = size.ok_or_else(|| bad("insert.picture", format!("the deck holds no `{member}`")))?;
    let free = optional(p, "free", "insert.picture")?.unwrap_or(true);
    let slide = current_slide(s, p, "insert.picture")?;
    let mut out = 0;
    s.edit_cards("Insert picture", true, |d| {
        let name = member.rsplit('/').next().unwrap_or(member);
        let alt = name.rsplit_once('.').map_or(name, |(a, _)| a).replace(['"', '<', '>', '&'], "");
        out = do_insert(
            d,
            slide,
            None,
            picture_block(member, size, &alt, free, d.stage_dimensions()),
            "insert.picture",
        )?;
        Ok([Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide, "block": out, "member": member }))
}

pub fn large_picture(bytes: usize, size: Option<(u32, u32)>) -> bool {
    bytes > 20 << 20 || size.is_some_and(|(w, h)| w > 8000 || h > 8000)
}

fn insert_picture(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(member) = optional::<&str>(p, "member", "insert.picture")? {
        return insert_member(s, p, member);
    }
    let (bytes, name) = payload(p, "insert.picture")?;
    let ext = lythos_model::image_ext(&bytes)
        .ok_or_else(|| bad("insert.picture", "this is not a PNG, JPEG, GIF or WebP picture"))?;
    let size = lythos_model::image_size(&bytes);
    let as_is = optional(p, "as_is", "insert.picture")?.unwrap_or(false);
    if !as_is && large_picture(bytes.len(), size) {
        return Err(bad(
            "insert.picture",
            "the picture is over 20 MB or 8000 px; shrink it first, or pass `as_is: true` to insert it anyway",
        ));
    }
    let free = optional(p, "free", "insert.picture")?.unwrap_or(true);
    let slide = current_slide(s, p, "insert.picture")?;
    let mut out = (0, String::new());
    s.edit_cards("Insert picture", true, |d| {
        let path = lythos_model::media_path(&name, ext, |m| d.archive.contains(m));
        d.archive.set(&path, bytes, now_secs())?;
        let alt = name.rsplit_once('.').map_or(name.as_str(), |(a, _)| a).replace(['"', '<', '>', '&'], "");
        let block = picture_block(&path, size, &alt, free, d.stage_dimensions());
        out = (do_insert(d, slide, None, block, "insert.picture")?, path);
        Ok([Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide, "block": out.0, "member": out.1 }))
}

fn img_replace(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.img_replace")?;
    if block_of(s, slide, block)?.kind() != Kind::Img {
        return Err(bad("block.img_replace", "this block is not a picture"));
    }
    let (bytes, name) = payload(p, "block.img_replace")?;
    let ext = lythos_model::image_ext(&bytes)
        .ok_or_else(|| bad("block.img_replace", "this is not a PNG, JPEG, GIF or WebP picture"))?;
    s.edit_cards("Replace picture", true, |d| {
        let path = lythos_model::media_path(&name, ext, |m| d.archive.contains(m));
        d.archive.set(&path, bytes, now_secs())?;
        let b = &mut d.text_mut()?.slides[slide].blocks[block];
        let alt = b.alt.clone().unwrap_or_default();
        b.img = Some(path.clone());
        b.html = Some(format!("<img class=\"lys-pic\" src=\"{path}\" alt=\"{alt}\">"));
        Ok([Request::Block { slide, block }])
    })?;
    Ok(Value::Null)
}

fn img_alt(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.alt")?;
    if block_of(s, slide, block)?.kind() != Kind::Img {
        return Err(bad("block.alt", "this block is not a picture"));
    }
    let text = str_of(p, "text", "block.alt")?.replace(['"', '<', '>', '&'], "");
    s.edit_cards("Alt text", true, |d| {
        let b = &mut d.text_mut()?.slides[slide].blocks[block];
        let path = b.img.clone().unwrap_or_default();
        b.alt = Some(text.clone());
        b.html = Some(format!("<img class=\"lys-pic\" src=\"{path}\" alt=\"{text}\">"));
        Ok([Request::Block { slide, block }])
    })?;
    Ok(Value::Null)
}

fn insert_link(s: &mut Session, p: &Value) -> Result<Value> {
    let href = lythos_model::html::clean_href(str_of(p, "href", "insert.link")?)
        .ok_or_else(|| bad("insert.link", "a link starts with http://, https:// or mailto:"))?;
    let (slide, block) = resolve_or_selection(s, p, "insert.link")?;
    if !matches!(block_of(s, slide, block)?.kind(), Kind::Title | Kind::Text) {
        return Err(bad("insert.link", "links go in titles and paragraphs"));
    }
    s.edit_cards("Link", false, |d| {
        let b = &mut d.text_mut()?.slides[slide].blocks[block];
        let html = b.title.clone().or_else(|| b.text.clone()).unwrap_or_default();
        let esc = lythos_model::html::esc_attr(href);
        let linked = lythos_model::normalise_inline(&format!("<a href=\"{esc}\">{html}</a>"));
        if b.title.is_some() {
            b.title = Some(linked)
        } else {
            b.text = Some(linked)
        }
        Ok([Request::Block { slide, block }])
    })?;
    Ok(Value::Null)
}

fn box_set(session: &mut Session, params: &Value) -> Result<Value> {
    let (slide, block) = resolve(session.doc()?, params, "box.set")?;
    let is_recognised_box =
        block_of(session, slide, block)?.html.as_deref().and_then(lythos_model::recognise_box).is_some();
    if !is_recognised_box {
        return Err(bad("box.set", "this block is not one of the deck's boxes"));
    }
    let prop = str_of(params, "prop", "box.set")?;
    let value = params.get("value").cloned().ok_or_else(|| bad("box.set", "`value` is required"))?;
    let style_key = match prop {
        "fill" => "background",
        "outline" | "outlineWidth" => "border",
        "radius" => "borderRadius",
        "shadow" => "boxShadow",
        "padding" => "padding",
        other => return Err(bad("box.set", format!("no box property {other}"))),
    };
    let existing_border =
        block_of(session, slide, block)?.style.as_ref().and_then(|style| style.get("border")).cloned();
    let mut set = Map::new();
    match prop {
        "outlineWidth" => {
            let width = value
                .as_f64()
                .filter(|width| (0.0..=20.0).contains(width))
                .ok_or_else(|| bad("box.set", "outline width is 0 to 20 px"))?;
            let colour = existing_border
                .as_deref()
                .and_then(|border| border.split_whitespace().last())
                .unwrap_or("#8E1F0E");
            set.insert(style_key.into(), json!(format!("{}px solid {colour}", trim_num(width))));
        }
        "outline" => {
            let colour = value.as_str().ok_or_else(|| bad("box.set", "outline is a colour"))?;
            let width =
                existing_border.as_deref().and_then(|border| border.split_whitespace().next()).unwrap_or("1.5px");
            set.insert(style_key.into(), json!(format!("{width} solid {colour}")));
        }
        _ => {
            set.insert(style_key.into(), value);
        }
    }
    super::block::edit_block(session, "Box style", slide, block, true, |target_block, dims| {
        apply_style(target_block, dims, "box.set", &set, &[])
    })
}

fn box_item(session: &mut Session, params: &Value, cmd: &str) -> Result<Value> {
    let (slide, block) = resolve(session.doc()?, params, cmd)?;
    let html = block_of(session, slide, block)?
        .html
        .clone()
        .ok_or_else(|| bad(cmd, "this block is not one of the deck's boxes"))?;
    let op = match cmd {
        "box.item_add" => ItemOp::Add,
        "box.item_remove" => ItemOp::Remove(optional(params, "index", cmd)?.unwrap_or(ItemOp::LAST)),
        _ => ItemOp::Move(required(params, "index", cmd)?, required(params, "to", cmd)?),
    };
    let updated_html = lythos_model::edit_items(&html, op).map_err(|err| bad(cmd, err))?;
    super::block::edit_block(session, "Edit box items", slide, block, false, |target_block, _| {
        target_block.html = Some(updated_html);
        Ok(())
    })
}

pub(crate) fn collect_images(doc: &DocState, blocks: &[Block], media: &mut Vec<(String, Vec<u8>)>) {
    for img in blocks.iter().filter_map(|b| b.img.as_ref()) {
        if let Some(entry) = doc.archive.get(img)
            && !media.iter().any(|(p, _)| p == img)
        {
            media.push((img.clone(), entry.bytes.to_vec()));
        }
    }
}

fn collect_clip(doc: &DocState, picks: &[(usize, usize)]) -> BlockClip {
    let blocks: Vec<_> = picks.iter().filter_map(|&(s, b)| doc.block(s, b).cloned()).collect();
    let mut media = Vec::new();
    collect_images(doc, &blocks, &mut media);
    BlockClip { blocks, media }
}

fn copy_blocks(s: &mut Session, cut: bool) -> Result<Value> {
    let picks = selected_blocks(s.doc()?);
    if picks.is_empty() {
        return Err(bad(if cut { "edit.cut" } else { "edit.copy" }, "nothing selected"));
    }
    let clip = collect_clip(s.synced_doc()?, &picks);
    if cut {
        // A mixed selection can include labels, which the block clipboard cannot carry.
        delete_set(s, picks)?;
    }
    let text = clip.to_text();
    s.clipboard = Some(clip);
    Ok(json!({ "text": text }))
}

pub(crate) fn adopt_image(d: &mut DocState, b: &mut Block, media: &[(String, Vec<u8>)]) -> Result<()> {
    let Some(img) = &mut b.img else { return Ok(()) };
    let Some((_, bytes)) = media.iter().find(|(p, _)| p == img) else { return Ok(()) };
    if let Some(existing) = d.archive.get(img) {
        if existing.bytes == bytes.as_slice() {
            return Ok(());
        }
        let ext = lythos_model::image_ext(bytes).unwrap_or("png");
        let path = lythos_model::media_path(img, ext, |m| d.archive.contains(m));
        b.html = b.html.take().map(|h| h.replace(img.as_str(), &path));
        *img = path;
    }
    d.archive.set(img, bytes.clone(), now_secs())?;
    Ok(())
}

fn insert_clip(s: &mut Session, clip: BlockClip, slide: usize, at: Option<usize>) -> Result<()> {
    let (label, cmd) = if at.is_some() { ("Duplicate", "edit.duplicate") } else { ("Paste", "edit.paste") };
    s.edit_cards(label, clip.blocks.iter().any(needs_runtime), |d| {
        for (i, mut block) in clip.blocks.into_iter().enumerate() {
            adopt_image(d, &mut block, &clip.media)?;
            if let Some(bx) = &mut block.box_ {
                bx.x = round2(bx.x + 1.0);
                bx.y = round2(bx.y + 1.78);
            }
            do_insert(d, slide, at.map(|first| first + i), block, cmd)?;
        }
        Ok([Request::Card { slide }])
    })
}

fn paste(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = match optional::<&str>(p, "text", "edit.paste")? {
        Some(t) => BlockClip::from_text(t)
            .ok_or_else(|| bad("edit.paste", "the text is not blocks copied from Lythos"))?,
        None => s.clipboard.clone().ok_or_else(|| bad("edit.paste", "nothing to paste"))?,
    };
    if clip.blocks.is_empty() {
        return Err(bad("edit.paste", "nothing to paste"));
    }
    let slide = current_slide(s, p, "edit.paste")?;
    let count = clip.blocks.len();
    insert_clip(s, clip, slide, None)?;
    Ok(json!({ "pasted": count }))
}

fn duplicate(s: &mut Session, _: &Value) -> Result<Value> {
    let picks = selected_blocks(s.doc()?);
    if picks.is_empty() {
        return Err(bad("edit.duplicate", "nothing selected"));
    }
    let clip = collect_clip(s.synced_doc()?, &picks);
    let at = picks.iter().map(|(_, b)| b + 1).max();
    insert_clip(s, clip, picks[0].0, at)?;
    Ok(Value::Null)
}

fn select_all(s: &mut Session, _: &Value) -> Result<Value> {
    let d = s.doc_mut()?;
    let slide = d.live.current().map(|sh| sh.card).or_else(|| d.selection.blocks().next().map(|(s, _)| s));
    let Some(slide) = slide else {
        return Err(bad("edit.select_all", "no card is showing"));
    };
    let n = d.slide(slide).map_or(0, |sl| sl.blocks.len());
    d.selection.targets = (0..n).map(|block| Target::Block { slide, block }).collect();
    Ok(json!({ "selected": n }))
}

const FONT_OPEN: &str = "/* lythos-fonts */";
const FONT_CLOSE: &str = "/* /lythos-fonts */";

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
    let clean = |t: &str| {
        t.chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
            .collect::<String>()
            .trim()
            .to_owned()
    };
    let family = p
        .get("family")
        .and_then(Value::as_str)
        .map(clean)
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| clean(stem));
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
        let css =
            d.archive.get("fonts.css").map(|e| String::from_utf8_lossy(&e.bytes).into_owned()).unwrap_or_default();
        let css = match (css.find(FONT_OPEN), css.find(FONT_CLOSE)) {
            (Some(_), Some(close)) => format!("{}{rule}\n{}", &css[..close], &css[close..]),
            _ => format!(
                "{css}{}{FONT_OPEN}\n{rule}\n{FONT_CLOSE}\n",
                if css.is_empty() || css.ends_with('\n') { "" } else { "\n" }
            ),
        };
        d.archive.set("fonts.css", css.into_bytes(), now_secs())?;
        let html = d
            .archive
            .get("index.html")
            .map(|e| String::from_utf8_lossy(&e.bytes).into_owned())
            .unwrap_or_default();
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
