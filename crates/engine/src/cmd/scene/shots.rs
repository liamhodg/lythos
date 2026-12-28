//! Shot and slide structure commands: creation, layouts, clipboard, ordering, hiding and objects.

use indexmap::IndexMap;
use lythos_model::{DeckText, ShotOverride, Slide};
use serde_json::{Value, json};

use super::{current_key, edit_stage, key_of};
use crate::cmd::layout::{adopt_image, collect_images};
use crate::cmd::{bad, optional, required, schema, str_of, unique_id};
use crate::{ClippedCard, DocState, Result, Session, ShotInfo, SlideClip};

pub(super) fn shot_new_schema() -> Value {
    let layouts: Vec<&str> = LAYOUTS.iter().map(|(id, _)| *id).collect();
    schema::obj(
        json!({ "base": schema::str_(), "layout": { "enum": layouts } }),
        &[],
        json!([{ "layout": "content" }]),
    )
}

fn selection_schema(mut properties: Value, required: &[&str], examples: Value) -> Value {
    properties["key"] = schema::str_();
    properties["keys"] = schema::keys();
    let mut spec = schema::obj(properties, required, examples);
    spec["not"] = json!({"required": ["key", "keys"]});
    schema::closed(spec)
}

pub(super) fn shot_keys_schema() -> Value {
    selection_schema(json!({}), &[], json!([{}, {"key":"intro"}, {"keys":["intro"]}]))
}

pub(super) fn shot_key_schema() -> Value {
    schema::closed(schema::obj(json!({ "key": schema::str_() }), &[], json!([{}])))
}

pub(super) fn shot_paste_schema() -> Value {
    schema::obj(json!({ "text": schema::str_(), "after": schema::str_() }), &[], json!([{}]))
}

pub(super) fn object_schema() -> Value {
    schema::obj(json!({ "name": schema::str_() }), &["name"], json!([{ "name": "mesh" }]))
}

pub(super) fn shot_hide_schema() -> Value {
    selection_schema(json!({ "hidden": schema::bool_() }), &[], json!([{ "hidden": true }]))
}

pub(super) fn shot_move_schema() -> Value {
    selection_schema(json!({ "to": schema::index() }), &["to"], json!([{ "to": 0 }]))
}

pub const LAYOUTS: &[(&str, &str)] = &[
    ("title", "Title slide"),
    ("content", "Title and text"),
    ("columns", "Two columns"),
    ("section", "Section header"),
    ("centred", "Centred text"),
    ("title-only", "Title only"),
    ("blank", "Blank"),
];

fn add_override(d: &mut DocState, shot: ShotOverride, seed: u64) -> Result<String> {
    let key = unique_id("lys-", seed, |k| d.live.shots.iter().any(|s| s.key == k) || d.shot_override(k).is_some());
    d.stage_mut()?.shots.get_or_insert_default().insert(key.clone(), shot);
    Ok(key)
}

fn root_base<'a>(d: &'a DocState, key: &'a str) -> &'a str {
    d.shot_override(key).and_then(|o| o.base.as_deref()).unwrap_or(key)
}

fn insert_slide(d: &mut DocState, at: usize, slide: Slide) -> Result<()> {
    let t = d.text_mut()?;
    t.slides.insert(at.min(t.slides.len()), slide);
    d.touch_text();
    Ok(())
}

fn empty_slide(layout: &str) -> Slide {
    let mut s = Slide { layout: layout.to_owned(), ..Slide::default() };
    s.blocks.push(lythos_model::Block { title: Some(String::new()), ..Default::default() });
    s
}

fn role(b: &lythos_model::Block) -> Option<&'static str> {
    if b.tag.is_some() {
        return Some("tag");
    }
    if b.title.is_some() {
        return Some("title");
    }
    if b.text.is_some() {
        return Some("text");
    }
    let html = b.html.as_deref()?.trim_start();
    ["mega", "sub", "auth"].into_iter().find(|c| html.starts_with(&format!("<div class=\"{c}\"")))
}

/// The look most of the deck's blocks of this role were given (colour, font, size and so on), so a
/// new one matches. A look only a few of them have is left off.
fn usual_style(t: &DeckText, want: &str) -> Option<IndexMap<String, String>> {
    const LOOK: [&str; 8] =
        ["color", "fontFamily", "fontSize", "fontWeight", "fontStyle", "letterSpacing", "lineHeight", "textAlign"];
    let like: Vec<_> =
        t.slides.iter().flat_map(|s| &s.blocks).filter(|b| b.box_.is_none() && role(b) == Some(want)).collect();
    let mut out = IndexMap::new();
    for key in LOOK {
        let mut count: IndexMap<&str, usize> = IndexMap::new();
        for v in like.iter().filter_map(|b| b.style.as_ref()?.get(key)) {
            *count.entry(v.as_str()).or_default() += 1;
        }
        if let Some((v, _)) = count.into_iter().find(|(_, n)| n * 2 > like.len()) {
            out.insert(key.to_owned(), v.to_owned());
        }
    }
    Some(out).filter(|o| !o.is_empty())
}

fn usual_top_left(t: &DeckText) -> String {
    let mut count: IndexMap<&str, usize> = IndexMap::new();
    for l in t.slides.iter().map(|s| s.layout.as_str()) {
        let mut words = l.split_whitespace();
        if words.next() == Some("lt") && words.all(|w| w != "cols") {
            *count.entry(l).or_default() += 1;
        }
    }
    count.into_iter().max_by_key(|(_, n)| *n).map_or_else(|| "lt".to_owned(), |(l, _)| l.to_owned())
}

fn laid_out(t: &DeckText, id: &str, tag: Option<String>) -> Option<Slide> {
    use lythos_model::Block;
    let dress = |mut b: Block| {
        b.style = role(&b).and_then(|r| usual_style(t, r));
        b
    };
    let title = || dress(Block { title: Some(String::new()), ..Default::default() });
    let text = |cls: Option<&str>| {
        dress(Block { text: Some(String::new()), cls: cls.map(str::to_owned), ..Default::default() })
    };
    let part =
        |cls: &str| dress(Block { html: Some(format!("<div class=\"{cls}\"></div>")), ..Default::default() });
    let chip = |name: String| dress(Block { tag: Some(name), ..Default::default() });
    let tag = tag.map(chip);
    let top_left = usual_top_left(t);
    let (layout, blocks): (&str, Vec<Block>) = match id {
        "title" => ("ct", vec![part("mega"), part("sub"), part("auth")]),
        "content" => (&top_left, tag.into_iter().chain([title(), text(None)]).collect()),
        "columns" => (
            "lt cols",
            tag.into_iter().chain([title(), text(Some("lys-left")), text(Some("lys-right"))]).collect(),
        ),
        "section" => ("ct", vec![chip(String::new()), part("mega"), part("sub")]),
        "centred" => ("ct", tag.into_iter().chain([title(), text(None)]).collect()),
        "title-only" => (&top_left, tag.into_iter().chain([title()]).collect()),
        "blank" => ("lt", Vec::new()),
        _ => return None,
    };
    Some(Slide { layout: layout.to_owned(), blocks, ..Slide::default() })
}

pub(super) fn shot_new(s: &mut Session, p: &Value) -> Result<Value> {
    let base = optional(p, "base", "shot.new")?.unwrap_or("$empty");
    let d = s.doc()?;
    let current = d.live.current().ok_or_else(|| bad("shot.new", "no current shot"))?;
    let after = group_of(d, &current.key, "shot.new")?;
    let layout = if base == "$empty" {
        "ct"
    } else {
        let b = d
            .live
            .shots
            .iter()
            .find(|x| x.key == base)
            .ok_or_else(|| bad("shot.new", format!("no shot {base}")))?;
        d.slide(b.card).map_or("ct", |sl| sl.layout.as_str())
    };
    let slide = match optional::<&str>(p, "layout", "shot.new")? {
        Some(id) => {
            let t = d.text.as_ref().ok_or_else(|| bad("shot.new", "this deck has no card text"))?;
            let tag = t.slides.get(current.card).and_then(|sl| {
                sl.blocks
                    .iter()
                    .find_map(|b| b.tag.clone().filter(|t| !t.replace("&nbsp;", " ").trim().is_empty()))
            });
            laid_out(t, id, tag).ok_or_else(|| bad("shot.new", format!("no layout {id}")))?
        }
        None => empty_slide(layout),
    };
    let shot = ShotOverride { base: Some(root_base(d, base).to_owned()), ..Default::default() };
    let clip = SlideClip { deck: d.uid, cards: vec![ClippedCard { slide, shots: vec![shot] }], media: vec![] };
    let keys = insert_clip(s, clip, after, "New shot", "shot.new")?;
    Ok(json!({ "key": keys[0] }))
}

pub(super) fn shot_continue(s: &mut Session, _: &Value) -> Result<Value> {
    let d = s.doc()?;
    let cur = d.live.cur;
    let key = current_key(d)?;
    let new_key = s.edit_shots("Continue card", |d| {
        let shot =
            ShotOverride { base: Some(root_base(d, &key).to_owned()), same: Some(true), ..Default::default() };
        let new_key = add_override(d, shot, d.id_seed())?;
        let continuation = ShotInfo { key: new_key.clone(), same: true, ..d.live.shots[cur].clone() };
        d.live.shots.insert(cur + 1, continuation);
        Ok(new_key)
    })?;
    Ok(json!({ "key": new_key }))
}

fn group_of(d: &DocState, key: &str, cmd: &str) -> Result<usize> {
    ShotInfo::card_groups(&d.live.shots)
        .position(|range| d.live.shots[range].iter().any(|shot| shot.key == key))
        .ok_or_else(|| bad(cmd, format!("no shot {key}")))
}

fn picked(d: &DocState, p: &Value, cmd: &str) -> Result<Vec<usize>> {
    let Some(keys) = optional::<Vec<&str>>(p, "keys", cmd)? else {
        return Ok(vec![group_of(d, &key_of(d, p, cmd)?, cmd)?]);
    };
    if p.get("key").is_some() {
        return Err(bad(cmd, "give either `key` or `keys`"));
    }
    let mut out = keys.into_iter().map(|k| group_of(d, k, cmd)).collect::<Result<Vec<_>>>()?;
    out.sort_unstable();
    out.dedup();
    if out.is_empty() {
        return Err(bad(cmd, "`keys` names no slide"));
    }
    Ok(out)
}

fn keys_of(d: &DocState, picks: &[usize]) -> Vec<String> {
    ShotInfo::card_groups(&d.live.shots)
        .enumerate()
        .filter(|(i, _)| picks.binary_search(i).is_ok())
        .flat_map(|(_, range)| &d.live.shots[range])
        .map(|shot| shot.key.clone())
        .collect()
}

fn collect_slides(s: &mut Session, p: &Value, cmd: &str) -> Result<SlideClip> {
    let d = s.synced_doc()?;
    let picks = picked(d, p, cmd)?;
    d.check_shot_mapping()?;
    let gs: Vec<_> = ShotInfo::card_groups(&d.live.shots).collect();
    let mut clip = SlideClip { deck: d.uid, ..Default::default() };
    for g in picks {
        let group = &d.live.shots[gs[g].clone()];
        let card = group[0].card;
        let slide = d.slide(card).cloned().ok_or_else(|| bad(cmd, "no such card"))?;
        collect_images(d, &slide.blocks, &mut clip.media);
        let shots = group
            .iter()
            .map(|sh| {
                let mut o = d.shot_override(&sh.key).cloned().unwrap_or_default();
                o.base = Some(root_base(d, &sh.key).to_owned());
                o.same = Some(sh.same);
                o
            })
            .collect();
        clip.cards.push(ClippedCard { slide, shots });
    }
    Ok(clip)
}

fn insert_clip(s: &mut Session, mut clip: SlideClip, after: usize, label: &str, cmd: &str) -> Result<Vec<String>> {
    let d = s.doc()?;
    let last = ShotInfo::card_groups(&d.live.shots)
        .nth(after)
        .and_then(|g| g.last())
        .ok_or_else(|| bad(cmd, "the stage has not listed its shots yet"))?;
    let card = d.live.shots[last].card;
    // Another deck's scenes are not here: its slides arrive over an empty one.
    if clip.deck != d.uid {
        let known: std::collections::HashSet<_> = d.live.shots.iter().map(|x| root_base(d, &x.key)).collect();
        for shot in clip.cards.iter_mut().flat_map(|c| &mut c.shots) {
            if shot.base.as_deref().is_none_or(|b| !known.contains(b)) {
                shot.base = Some("$empty".into());
            }
        }
    }
    let count = clip.cards.len();
    let seed = d.id_seed();
    let mut made = Vec::new();
    s.edit_shots(label, |dd| {
        let mut inserted = Vec::new();
        for (c, ClippedCard { mut slide, shots }) in clip.cards.into_iter().enumerate() {
            for (n, mut shot) in shots.into_iter().enumerate() {
                let same = n > 0;
                shot.same = Some(same);
                let key = add_override(dd, shot, seed.wrapping_add(made.len() as u64))?;
                made.push(key.clone());
                inserted.push(ShotInfo { key, card: card + 1 + c, same, poster: 7.0, ..Default::default() });
            }
            let seed = dd.id_seed() ^ (c as u64) << 8;
            for (n, b) in slide.blocks.iter_mut().enumerate() {
                adopt_image(dd, b, &clip.media)?;
                if b.id.is_some() {
                    b.id = Some(crate::cmd::block::new_id(dd.text_mut()?, seed.wrapping_add(n as u64)));
                }
            }
            insert_slide(dd, card + 1 + c, slide)?;
        }
        for sh in dd.live.shots.iter_mut().filter(|sh| sh.card > card) {
            sh.card += count;
        }
        let first = last + 1;
        dd.live.shots.splice(first..first, inserted);
        dd.live.cur = first;
        Ok(())
    })?;
    Ok(made)
}

pub(super) fn shot_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = collect_slides(s, p, "shot.copy")?;
    let text = clip.to_text();
    s.slide_clipboard = Some(clip);
    Ok(json!({ "text": text }))
}

pub(super) fn shot_cut(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = collect_slides(s, p, "shot.cut")?;
    let text = clip.to_text();
    // Deleting can be refused (a deck keeps one card): the clipboard changes only if it is not.
    shot_delete(s, p)?;
    s.slide_clipboard = Some(clip);
    Ok(json!({ "text": text }))
}

pub(super) fn shot_paste(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = match optional::<&str>(p, "text", "shot.paste")? {
        Some(t) => SlideClip::from_text(t)
            .ok_or_else(|| bad("shot.paste", "the text is not slides copied from Lythos"))?,
        None => s.slide_clipboard.clone().ok_or_else(|| bad("shot.paste", "nothing to paste"))?,
    };
    if clip.cards.is_empty() {
        return Err(bad("shot.paste", "nothing to paste"));
    }
    if clip
        .cards
        .iter()
        .any(|card| card.shots.is_empty() || card.shots.iter().skip(1).any(|shot| shot.same == Some(false)))
    {
        return Err(bad("shot.paste", "each copied card must contain one group of shots"));
    }
    let d = s.doc()?;
    let after = match optional::<&str>(p, "after", "shot.paste")? {
        Some(k) => group_of(d, k, "shot.paste")?,
        None => group_of(d, &current_key(d)?, "shot.paste")?,
    };
    let keys = insert_clip(s, clip, after, "Paste slides", "shot.paste")?;
    Ok(json!({ "keys": keys }))
}

pub(super) fn shot_duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = collect_slides(s, p, "shot.duplicate")?;
    let after = picked(s.doc()?, p, "shot.duplicate")?.last().copied().unwrap_or(0);
    let keys = insert_clip(s, clip, after, "Duplicate shot", "shot.duplicate")?;
    Ok(json!({ "keys": keys }))
}

pub(super) fn remove_object(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_of(p, "name", "scene.remove_object")?.to_owned();
    if !s.doc()?.live.groups.contains(&name) {
        return Err(bad("scene.remove_object", format!("the scene has no object named {name}")));
    }
    edit_stage(s, "Remove 3D object", false, |st| {
        let r = st.removed.get_or_insert_with(Default::default);
        if !r.contains(&name) {
            r.push(name.clone());
        }
        Ok(())
    })?;
    Ok(json!({ "removed": name }))
}

pub(super) fn restore_object(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_of(p, "name", "scene.restore_object")?.to_owned();
    edit_stage(s, "Restore 3D object", false, |st| {
        if let Some(r) = st.removed.as_mut() {
            r.retain(|x| x != &name);
            if r.is_empty() {
                st.removed = None;
            }
        }
        Ok(())
    })?;
    Ok(json!({ "restored": name }))
}

pub(super) fn shot_hide(session: &mut Session, params: &Value) -> Result<Value> {
    let doc = session.doc()?;
    let keys = keys_of(doc, &picked(doc, params, "shot.hide")?);
    let currently_hidden = doc.shot_hidden(&keys[0]);
    let hide = optional(params, "hidden", "shot.hide")?.unwrap_or(!currently_hidden);
    let label = if hide { "Hide shot" } else { "Show shot" };
    edit_stage(session, label, false, |stage| {
        let overrides = stage.shots.get_or_insert_with(Default::default);
        for key in &keys {
            let entry = overrides.entry(key.clone()).or_default();
            entry.hidden = hide.then_some(true);
        }
        Ok(())
    })?;
    Ok(json!({ "hidden": hide, "shots": keys }))
}

pub(super) fn shot_join(session: &mut Session, params: &Value) -> Result<Value> {
    let doc = session.doc()?;
    let key = key_of(doc, params, "shot.join")?;
    let group_index = group_of(doc, &key, "shot.join")?;
    if group_index == 0 {
        return Err(bad("shot.join", "the first slide has nothing before it to join"));
    }
    let first = ShotInfo::card_groups(&doc.live.shots).nth(group_index).ok_or(crate::EngineError::Stale)?.start;
    let lead_shot = &doc.live.shots[first];
    let card_index = lead_shot.card;
    let first_key = lead_shot.key.clone();
    session.edit_shots("Join slide", |doc| {
        let entry = doc.stage_mut()?.shots.get_or_insert_default().entry(first_key.clone()).or_default();
        entry.same = Some(true);
        let text = doc.text_mut()?;
        if card_index == 0 || card_index >= text.slides.len() {
            return Err(bad("shot.join", "the shot has no matching card"));
        }
        text.slides.remove(card_index);
        doc.touch_text();
        doc.live.shots[first].same = true;
        for shot in &mut doc.live.shots[first..] {
            shot.card = shot.card.checked_sub(1).ok_or_else(|| bad("shot.join", "inconsistent card indices"))?;
        }
        Ok(())
    })?;
    Ok(json!({ "joined": first_key }))
}

pub(super) fn shot_delete(session: &mut Session, params: &Value) -> Result<Value> {
    let doc = session.doc()?;
    let selected_groups = picked(doc, params, "shot.delete")?;
    let shot_groups: Vec<_> = ShotInfo::card_groups(&doc.live.shots).collect();
    if selected_groups.len() >= shot_groups.len() {
        return Err(bad("shot.delete", "a deck keeps at least one card"));
    }
    let mut removed_cards: Vec<usize> =
        selected_groups.iter().map(|&group_index| doc.live.shots[shot_groups[group_index].start].card).collect();
    removed_cards.sort_unstable();
    removed_cards.dedup();
    let removed_keys = keys_of(doc, &selected_groups);

    session.edit_shots("Delete shot", |doc| {
        if let Some(overrides) = doc.stage_mut()?.shots.as_mut() {
            for key in &removed_keys {
                if overrides.get(key).is_some_and(|entry| entry.base.is_some()) {
                    overrides.shift_remove(key);
                }
            }
        }
        let text = doc.text_mut()?;
        for &card in removed_cards.iter().rev() {
            if card >= text.slides.len() {
                return Err(bad("shot.delete", "the shot has no matching card"));
            }
            text.slides.remove(card);
        }
        doc.touch_text();

        let surviving_before_cur =
            doc.live.shots.iter().take(doc.live.cur).filter(|shot| !removed_keys.contains(&shot.key)).count();
        doc.live.shots.retain(|shot| !removed_keys.contains(&shot.key));
        for shot in &mut doc.live.shots {
            shot.card -= removed_cards.partition_point(|&card| card < shot.card);
        }
        doc.live.cur = surviving_before_cur.min(doc.live.shots.len().saturating_sub(1));
        Ok(())
    })?;
    Ok(json!({ "deleted": removed_keys }))
}

pub(super) fn shot_move(session: &mut Session, params: &Value) -> Result<Value> {
    let doc = session.doc()?;
    let selected_groups = picked(doc, params, "shot.move")?;
    let shot_groups: Vec<_> = ShotInfo::card_groups(&doc.live.shots).collect();
    let mut order: Vec<_> =
        (0..shot_groups.len()).filter(|group| selected_groups.binary_search(group).is_err()).collect();
    let destination: usize = required(params, "to", "shot.move")?;
    if destination > order.len() {
        return Err(bad("shot.move", "`to` is a card position that exists"));
    }
    order.splice(destination..destination, selected_groups.iter().copied());
    if order.iter().copied().eq(0..shot_groups.len()) {
        return Ok(Value::Null);
    }

    // Apply one permutation to all three views of the deck. A group may contain
    // multiple shots, while a template can have more scenes than editable cards.
    let moved_keys = keys_of(doc, &selected_groups);
    let slots: Vec<_> = shot_groups.iter().map(|g| doc.live.shots[g.start].card).collect();
    session.edit_shots("Move shot", |doc| {
        let slides = &mut doc.text_mut()?.slides;
        if slots.windows(2).any(|w| w[0] >= w[1]) || slots.iter().any(|&slot| slot >= slides.len()) {
            return Err(bad("shot.move", "each group must have a distinct card"));
        }
        let mut cards: Vec<_> = slots.iter().map(|&slot| std::mem::take(&mut slides[slot])).collect();
        for (&slot, &old) in slots.iter().zip(&order) {
            slides[slot] = std::mem::take(&mut cards[old]);
        }
        doc.touch_text();

        let mut shots = std::mem::take(&mut doc.live.shots);
        doc.live.shots.reserve(shots.len());
        for (new, &old) in order.iter().enumerate() {
            if new == destination {
                doc.live.cur = doc.live.shots.len();
            }
            for i in shot_groups[old].clone() {
                let mut shot = std::mem::take(&mut shots[i]);
                shot.card = slots[new];
                doc.live.shots.push(shot);
            }
        }
        Ok(())
    })?;
    Ok(json!({ "moved": moved_keys }))
}
