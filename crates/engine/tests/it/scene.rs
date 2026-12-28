use lythos_engine::{Request, Session, ShotInfo};
use serde_json::{Value, json};

fn opened() -> Session {
    let mut s = super::opened();
    // The page lists 31 shots. Shot 4 continues card 3 (zero-based).
    let uid = s.doc().unwrap().uid;
    let mut card = 0usize;
    let shots: Vec<ShotInfo> = (0..31)
        .map(|i| {
            let same = i == 4;
            if i > 0 && !same {
                card += 1;
            }
            ShotInfo { key: format!("k{i}"), same, card, poster: 7.0, ..Default::default() }
        })
        .collect();
    s.stage_ready(uid, shots, 2, vec!["st".into(), "riemann".into()]);
    s.stage_nav(uid, 6);
    s
}

fn stage(s: &Session) -> lythos_model::StageData {
    s.doc().unwrap().stage().cloned().unwrap_or_default()
}

fn text_of(s: &Session, path: &str) -> String {
    s.doc()
        .unwrap()
        .archive()
        .get(path)
        .map(|e| String::from_utf8_lossy(&e.bytes).into_owned())
        .unwrap_or_default()
}

fn steps(s: &mut Session) -> usize {
    s.execute("edit.history", &json!({})).unwrap()["undo"].as_array().unwrap().len()
}

pub(super) fn three_cards() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let keys = ["intro", "second", "last"];
    let text = json!({"slides": keys.map(|title| json!({"blocks":[{"title":title}]}))});
    let stage = json!({"lythos":1,"order":keys,"shots":{
        "second":{"base":"intro","same":false}, "last":{"base":"intro","same":false}
    }});
    let encode = |v: Value| lythos_engine::cmd::base64_encode(v.to_string().as_bytes());
    s.execute(
        "archive.apply",
        &json!({"files":[
            {"member":"text.json","base64":encode(text)}, {"member":"stage.json","base64":encode(stage)}
        ]}),
    )
    .unwrap();
    let shots = keys
        .into_iter()
        .enumerate()
        .map(|(card, key)| ShotInfo { key: key.into(), card, ..Default::default() })
        .collect();
    s.stage_ready(s.doc().unwrap().uid, shots, 2, vec![]);
    s.take_requests();
    s
}

fn assert_cards(s: &Session, expected: &[&str]) {
    let d = s.doc().unwrap();
    assert_eq!(d.stage().unwrap().order.as_deref().unwrap(), expected);
    let titles: Vec<_> =
        d.text().unwrap().slides.iter().map(|sl| sl.blocks[0].title.as_deref().unwrap()).collect();
    assert_eq!(titles, expected);
}

#[test]
fn deleting_after_undo_before_the_next_stage_listing_preserves_the_right_cards_on_disk() {
    let mut s = three_cards();
    s.execute("shot.delete", &json!({"key":"intro"})).unwrap();
    s.take_requests();
    s.undo().unwrap();
    s.take_requests();
    s.execute("shot.delete", &json!({"key":"second"})).unwrap();
    assert_cards(&s, &["intro", "last"]);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("after-undo.lys");
    s.execute("file.save_as", &json!({"path":path})).unwrap();
    let mut reopened = Session::new();
    reopened.execute("file.open", &json!({"path":path})).unwrap();
    assert_cards(&reopened, &["intro", "last"]);
}

#[test]
fn a_late_listing_with_the_same_card_count_cannot_redirect_a_delete() {
    let mut s = three_cards();
    let uid = s.doc().unwrap().uid;
    let old = s.doc().unwrap().live.shots.clone();
    s.execute("shot.move", &json!({"key":"intro","to":2})).unwrap();
    let current = s.doc().unwrap().live.shots.clone();
    let before = super::observe(&s);
    assert!(!s.stage_ready(uid, old, 2, vec![]));
    assert_eq!(super::observe(&s), before);
    assert_eq!(s.doc().unwrap().live.shots, current);
    assert!(s.stage_ready(uid, current, 2, vec![]));
    s.execute("shot.delete", &json!({"key":"second"})).unwrap();
    assert_cards(&s, &["last", "intro"]);
}

#[test]
fn undoing_the_first_move_protects_the_implicit_order_from_a_late_page() {
    let mut s = opened();
    let uid = s.doc().unwrap().uid;
    let original = s.doc().unwrap().live.shots.clone();
    let mut slides = s.doc().unwrap().text().unwrap().slides.clone();
    s.execute("shot.move", &json!({"key":"k0","to":2})).unwrap();
    let late = s.doc().unwrap().live.shots.clone();
    s.undo().unwrap();
    assert!(stage(&s).order.is_none());
    assert!(!s.stage_ready(uid, late, 2, vec![]));
    assert_eq!(s.doc().unwrap().live.shots, original);
    s.execute("shot.delete", &json!({"key":"k1"})).unwrap();
    slides.remove(1);
    assert_eq!(s.doc().unwrap().text().unwrap().slides, slides);
}

#[test]
fn a_replaced_stage_needs_a_new_listing_and_history_keeps_both_mappings() {
    let mut s = three_cards();
    let uid = s.doc().unwrap().uid;
    let before = s.doc().unwrap().live.shots.clone();
    s.execute("shot.move", &json!({"key":"last","to":0})).unwrap();
    let moved = s.doc().unwrap().live.shots.clone();
    let mut stage = stage(&s);
    stage.order = Some(before.iter().map(|sh| sh.key.clone()).collect());
    let base64 = lythos_engine::cmd::base64_encode(stage.to_json().unwrap().as_bytes());
    s.execute("archive.replace", &json!({"member":"stage.json","base64":base64})).unwrap();
    assert!(s.doc().unwrap().live.shots.is_empty());
    assert!(s.execute("shot.delete", &json!({"key":"second"})).is_err());
    assert!(s.stage_ready(uid, before.clone(), 2, vec![]));
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().live.shots, moved);
    s.redo().unwrap();
    assert_eq!(s.doc().unwrap().live.shots, before);
}

#[test]
fn continuations_and_joins_update_the_live_groups_and_round_trip_through_history() {
    let mut s = three_cards();
    let uid = s.doc().unwrap().uid;
    s.stage_nav(uid, 1);
    let before = s.doc().unwrap().live.shots.clone();
    let key = s.execute("shot.continue", &json!({})).unwrap()["key"].clone();
    let continued = s.doc().unwrap().live.shots.clone();
    assert_eq!(continued[2].key, key);
    assert!(continued[2].same);
    assert_eq!(continued[2].card, 1);
    s.execute("shot.join", &json!({"key":key})).unwrap();
    let joined = s.doc().unwrap().live.shots.clone();
    assert!(joined[1].same);
    assert_eq!(joined.iter().map(|sh| sh.card).collect::<Vec<_>>(), [0, 0, 0, 1]);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().live.shots, continued);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().live.shots, before);
    s.redo().unwrap();
    s.redo().unwrap();
    assert_eq!(s.doc().unwrap().live.shots, joined);
    s.execute("shot.delete", &json!({"key":key})).unwrap();
    assert_cards(&s, &["last"]);
}

#[test]
fn invalid_scene_parameters_leave_content_selection_and_redo_untouched() {
    let mut s = three_cards();
    s.execute("design.var", &json!({"name":"--accent","value":"red"})).unwrap();
    s.execute("scene.speed", &json!({"value":2})).unwrap();
    s.execute("shot.delete", &json!({"key":"last"})).unwrap();
    s.undo().unwrap();
    let before = super::observe(&s);
    let shots = s.doc().unwrap().live.shots.clone();
    for (id, params) in [
        ("shot.delete", json!({"keys":[null]})),
        ("shot.cut", json!({"keys":["second",null]})),
        ("shot.delete", json!({"key":false})),
        ("shot.delete", json!({"keys":"second"})),
        ("shot.delete", json!([])),
        ("scene.speed", json!({})),
        ("design.var", json!({"name":"--accent","value":false})),
        ("design.var", json!({"name":"--accent"})),
        ("stage.prune", json!({"shots":["second", 3]})),
    ] {
        assert!(
            matches!(s.execute(id, &params), Err(lythos_engine::EngineError::BadParams { .. })),
            "{id} {params}"
        );
        assert_eq!(super::observe(&s), before, "{id} {params}");
        assert_eq!(s.doc().unwrap().live.shots, shots);
        assert!(s.slide_clipboard.is_none());
    }
    s.redo().unwrap();
    assert_cards(&s, &["intro", "second"]);
    s.execute("design.var", &json!({"name":"--accent","value":null})).unwrap();
    s.execute("scene.speed", &json!({"value":null})).unwrap();
    assert!(stage(&s).vars.is_none());
    assert!(stage(&s).speed.is_none());
}

#[test]
fn the_first_scene_edit_patches_the_engine_and_installs_the_runtime() {
    let mut s = opened();
    assert!(!text_of(&s, "app.js").contains("lythos-hook"));
    s.execute("scene.speed", &json!({ "value": 0.5 })).unwrap();
    assert!(text_of(&s, "app.js").contains("window.__lysPre"));
    assert!(text_of(&s, "src/main.js").contains("lythos-hook"));
    assert!(s.doc().unwrap().archive().contains("lythos.js"));
    assert!(s.take_requests().iter().any(|r| matches!(r, Request::Reload)));
    assert_eq!(stage(&s).speed, Some(0.5));
    s.execute("scene.speed", &json!({ "value": 2.0 })).unwrap();
    let r = s.take_requests();
    assert!(r.iter().any(|r| matches!(r, Request::Stage)) && !r.iter().any(|r| matches!(r, Request::Reload)));
    s.execute("scene.speed", &json!({ "value": 1.0 })).unwrap();
    assert_eq!(stage(&s).speed, None);
    assert!(s.execute("scene.speed", &json!({ "value": 9.0 })).is_err());
}

#[test]
fn shot_fields_are_validated_and_reset_by_unset() {
    let mut s = opened();
    s.execute(
        "shot.set",
        &json!({ "key": "k11", "set": { "rate": 2.0, "tMax": 5.0, "still": true, "travel": { "dur": 1.2 } } }),
    )
    .unwrap();
    let o = stage(&s).shots.unwrap()["k11"].clone();
    assert_eq!((o.rate, o.t_max, o.still), (Some(2.0), Some(Some(5.0)), Some(true)));
    assert_eq!(o.travel.unwrap().dur, Some(1.2));
    s.execute("shot.set", &json!({"key":"k11","set":{"rate":1.5}})).unwrap();
    assert_eq!(stage(&s).shots.unwrap()["k11"].t_max, Some(Some(5.0)), "omission preserves the stop time");
    let before = super::observe(&s);
    let e = s
        .execute("shot.set", &json!({"strict":true,"key":"k11","set":{"rate":1.25},"unset":["tMax",3]}))
        .unwrap_err();
    assert!(e.to_string().contains("unset[1]"));
    assert_eq!(super::observe(&s), before);
    let before = super::observe(&s);
    let patch = json!({"key":"k11", "set":{"rate":3.0}, "unset":["unknown"]});
    assert!(s.execute("shot.set", &patch).is_err());
    assert_eq!(super::observe(&s), before);
    assert!(s.execute("shot.set", &json!({ "key": "k11", "set": { "rate": 50.0 } })).is_err());
    s.execute("shot.set", &json!({ "key": "k11", "set": { "tMax": null } })).unwrap();
    assert_eq!(stage(&s).shots.unwrap()["k11"].t_max, Some(None), "null clears the stop time and is kept");
    s.execute("shot.set", &json!({ "key": "k11", "unset": ["rate", "tMax", "still", "travel"] })).unwrap();
    assert!(stage(&s).shots.is_none() || stage(&s).shots.unwrap().get("k11").is_none_or(|o| o.rate.is_none()));
}

fn authored() -> Value {
    json!({ "samples": [
        { "t": 0.0, "pos": [0.0, 10.0, 40.0], "target": [0.0, 0.0, 0.0] },
        { "t": 2.5, "pos": [5.0, 10.0, 30.0], "target": [0.0, 0.0, 0.0] },
        { "t": 7.0, "pos": [8.0, 10.0, 28.0], "target": [0.0, 0.0, 0.0] } ],
        "settle": 2.5, "drift": [0.1, 0.0, 0.0] })
}

#[test]
fn the_first_camera_edit_converts_to_keys_in_one_undo_step_and_persists() {
    let mut s = opened();
    let before = steps(&mut s);
    let r =
        s.execute("camera.edit", &json!({ "key": "k6", "op": "orbit", "dx": 100.0, "dy": 0.0, "playhead": 2.5, "authored": authored() })).unwrap();
    assert_eq!(r["index"], 1);
    assert_eq!(steps(&mut s), before + 1, "conversion and edit are one step");
    let cam = stage(&s).shots.unwrap()["k6"].cam.clone().unwrap();
    assert_eq!(cam.mode, "keys");
    let keys = cam.keys.unwrap();
    assert_eq!(keys.iter().map(|k| k.t).collect::<Vec<_>>(), [0.0, 2.5, 7.0]);
    assert_ne!(keys[1].pos, [5.0, 10.0, 30.0], "the key at the playhead moved");
    assert_eq!(keys[0].pos, [0.0, 10.0, 40.0], "the others are as authored");
    assert_eq!(cam.drift, Some([0.1, 0.0, 0.0]));
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("c.lys");
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    let mut s2 = Session::new();
    s2.execute("file.open", &json!({ "path": out })).unwrap();
    assert_eq!(
        s2.doc().unwrap().stage().unwrap().shots.as_ref().unwrap()["k6"].cam.as_ref().unwrap().mode,
        "keys"
    );
    s.execute("camera.edit", &json!({ "key": "k6", "op": "dolly", "delta": -200.0, "playhead": 7.0 })).unwrap();
    s.execute("camera.reset", &json!({ "key": "k6" })).unwrap();
    assert!(stage(&s).shots.as_ref().is_none_or(|m| m.get("k6").is_none_or(|o| o.cam.is_none())));
}

#[test]
fn a_drag_starts_from_what_the_stage_shows_and_leaves_the_camera_where_it_was_let_go() {
    let mut s = opened();
    s.execute(
        "camera.edit",
        &json!({ "key": "k6", "op": "orbit", "dx": 0.0, "dy": 0.0, "playhead": 4.0, "authored": authored() }),
    )
    .unwrap();
    let cam = stage(&s).shots.unwrap()["k6"].cam.clone().unwrap();
    let keys = cam.keys.unwrap();
    assert_eq!(keys.iter().map(|k| k.t).collect::<Vec<_>>(), [0.0, 2.5, 4.0, 7.0]);
    // Smoothstep between the keys at 2.5 s and 7 s, a third of the way along.
    let x = 1.0 / 3.0_f64;
    let k = x * x * (3.0 - 2.0 * x);
    let shown = [5.0 + 3.0 * k, 10.0, 30.0 - 2.0 * k];
    for i in 0..3 {
        assert!(
            (keys[2].pos[i] - shown[i]).abs() < 0.01,
            "a zero drag leaves the camera as shown: {:?} vs {:?}",
            keys[2].pos,
            shown
        );
    }
    assert_eq!(cam.drift, Some([0.1, 0.0, 0.0]), "later keys remain, so the authored push-in is untouched");
    s.execute("camera.edit", &json!({ "key": "k6", "op": "orbit", "dx": 50.0, "dy": 0.0, "playhead": 9.0 }))
        .unwrap();
    let cam = stage(&s).shots.unwrap()["k6"].cam.clone().unwrap();
    assert_eq!(cam.drift, None);
    let last = cam.keys.unwrap().last().cloned().unwrap();
    assert!((last.t - 9.0).abs() < 1e-9);
}

#[test]
fn editing_the_latest_camera_key_stops_drift_even_when_the_file_is_unsorted() {
    let mut s = three_cards();
    let mut samples = authored()["samples"].take();
    samples.as_array_mut().unwrap().reverse();
    let mut data = serde_json::to_value(stage(&s)).unwrap();
    data["shots"]["intro"]["cam"] = json!({"mode":"keys","keys":samples,"drift":[0.1,0,0]});
    let base64 = lythos_engine::cmd::base64_encode(data.to_string().as_bytes());
    s.execute("archive.replace", &json!({"member":"stage.json","base64":base64})).unwrap();
    s.execute("camera.edit", &json!({"key":"intro","op":"orbit","playhead":7.0,"dx":50.0})).unwrap();
    assert_eq!(stage(&s).shots.unwrap()["intro"].cam.as_ref().unwrap().drift, None);
}

#[test]
fn camera_edits_need_samples_the_first_time_and_validate_their_numbers() {
    let mut s = opened();
    assert!(s.execute("camera.edit", &json!({ "key": "k6", "op": "orbit", "dx": 1.0 })).is_err());
    s.execute("camera.edit", &json!({ "key": "k6", "op": "fov", "fov": 55.0, "authored": authored() })).unwrap();
    assert_eq!(stage(&s).shots.unwrap()["k6"].cam.as_ref().unwrap().fov, Some(55.0));
    assert!(s.execute("camera.edit", &json!({ "key": "k6", "op": "fov", "fov": 5.0 })).is_err());
    s.execute("camera.edit", &json!({ "key": "k6", "op": "add_key", "playhead": 4.0 })).unwrap();
    assert_eq!(stage(&s).shots.unwrap()["k6"].cam.as_ref().unwrap().keys.as_ref().unwrap().len(), 4);
    s.execute("camera.edit", &json!({ "key": "k6", "op": "set", "index": 0, "pos": [1.0, 2.0, 3.0] })).unwrap();
    assert_eq!(
        stage(&s).shots.unwrap()["k6"].cam.as_ref().unwrap().keys.as_ref().unwrap()[0].pos,
        [1.0, 2.0, 3.0]
    );
}

#[test]
fn adding_near_a_camera_key_reuses_it_and_deleting_the_last_selects_its_neighbor() {
    let mut s = opened();
    for t in [2.5, 2.54] {
        let edit = json!({"op":"add_key","playhead":t,"authored":authored()});
        let result = s.execute("camera.edit", &edit).unwrap();
        assert_eq!((result["index"].as_u64(), result["t"].as_f64()), (Some(1), Some(2.5)));
        let cam = stage(&s).shots.unwrap()["k6"].cam.clone().unwrap();
        assert_eq!(cam.keys.unwrap().len(), 3);
    }
    let add = s.execute("camera.edit", &json!({"op":"add_key","playhead":2.55})).unwrap();
    assert_eq!(add["index"], 2, "exactly 50 ms apart is a distinct key");
    s.execute("edit.undo", &json!({})).unwrap();
    let remove = json!({"op":"delete_key","index":2});
    let edit = lythos_engine::cmd::scene::CameraEdit::decode(&remove).unwrap();
    assert_eq!(edit.preview(&s).unwrap().0, [5.0, 10.0, 30.0]);
    assert_eq!(s.execute("camera.edit", &remove).unwrap()["index"], 1);
}

#[test]
fn a_label_offset_persists_as_dx() {
    let mut s = opened();
    s.execute("label.set", &json!({ "id": "0:support", "set": { "dx": 40.0 } })).unwrap();
    assert_eq!(stage(&s).labels.unwrap()["0:support"].dx, Some(40.0));
    s.execute("label.set", &json!({ "id": "0:support", "unset": ["dx"] })).unwrap();
    assert!(stage(&s).labels.is_none() || stage(&s).labels.unwrap().get("0:support").is_none());
}

#[test]
fn label_text_keeps_its_placeholders() {
    let mut s = opened();
    assert!(s.execute("label.text", &json!({ "text": "n = {0}", "value": "size" })).is_err());
    s.execute("label.text", &json!({ "text": "n = {0}", "value": "size {0}" })).unwrap();
    assert_eq!(s.doc().unwrap().text().unwrap().labels["n = {0}"], "size {0}");
}

#[test]
fn a_new_empty_shot_after_shot_3_gives_32_shots_and_31_slides() {
    let mut s = opened();
    let uid = s.doc().unwrap().uid;
    s.stage_nav(uid, 2);
    let slides_before = s.doc().unwrap().text().unwrap().slides.len();
    let r = s.execute("shot.new", &json!({ "base": "$empty" })).unwrap();
    let key = r["key"].as_str().unwrap().to_owned();
    assert!(key.starts_with("lys-") && key.len() == 10);
    let st = stage(&s);
    let order = st.order.clone().unwrap();
    assert_eq!(order.len(), 32);
    assert_eq!(order[3], key, "inserted after shot 3 (index 2)");
    assert_eq!(st.shots.unwrap()[&key].base.as_deref(), Some("$empty"));
    let slides = &s.doc().unwrap().text().unwrap().slides;
    assert_eq!(slides.len(), slides_before + 1);
    assert_eq!(slides[3].layout, "ct");
    assert_eq!(slides[3].blocks[0].title.as_deref(), Some(""));
    assert!(s.take_requests().iter().any(|r| matches!(r, Request::Reload)));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().stage().is_none_or(|st| st.order.is_none()));
    assert_eq!(s.doc().unwrap().text().unwrap().slides.len(), slides_before);
}

#[test]
fn continue_duplicate_delete_and_move_keep_slides_and_shots_in_step() {
    let mut s = opened();
    let uid = s.doc().unwrap().uid;
    s.stage_nav(uid, 6);
    let n0 = s.doc().unwrap().text().unwrap().slides.len();
    let c = s.execute("shot.continue", &json!({})).unwrap()["key"].as_str().unwrap().to_owned();
    let st = stage(&s);
    assert_eq!(st.shots.as_ref().unwrap()[&c].same, Some(true));
    assert_eq!(st.shots.as_ref().unwrap()[&c].base.as_deref(), Some("k6"));
    assert_eq!(s.doc().unwrap().text().unwrap().slides.len(), n0, "no new card");
    let d = s.execute("shot.duplicate", &json!({ "key": "k8" })).unwrap();
    assert_eq!(d["keys"].as_array().unwrap().len(), 1);
    assert_eq!(s.doc().unwrap().text().unwrap().slides.len(), n0 + 1);
    let slides = &s.doc().unwrap().text().unwrap().slides;
    let ids: Vec<_> = slides[8].blocks.iter().chain(&slides[9].blocks).filter_map(|b| b.id.clone()).collect();
    let mut uniq = ids.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(ids.len(), uniq.len(), "the copy has fresh block ids");
    s.execute("shot.move", &json!({ "key": "k9", "to": 0 })).unwrap();
    assert_eq!(stage(&s).order.unwrap()[0], "k9");
    let n1 = s.doc().unwrap().text().unwrap().slides.len();
    s.execute("shot.delete", &json!({ "key": "k10" })).unwrap();
    assert_eq!(s.doc().unwrap().text().unwrap().slides.len(), n1 - 1);
    assert!(!stage(&s).order.unwrap().contains(&"k10".to_owned()));
}

#[test]
fn scene_commands_refuse_a_deck_whose_engine_has_no_anchors() {
    let mut s = super::opened();
    let id = s.doc().unwrap().uid;
    s.stage_ready(id, vec![ShotInfo { key: "a".into(), ..Default::default() }], 2, vec![]);
    s.execute("archive.remove", &json!({ "member": "app.js" })).ok();
    let e = s.execute("scene.speed", &json!({ "value": 0.5 }));
    assert!(e.is_err(), "no app.js, no anchors, level 1");
}

#[test]
fn overrides_for_shots_or_labels_that_do_not_exist_are_listed_and_can_be_removed() {
    let mut s = opened();
    s.execute("shot.set", &json!({ "key": "gone", "set": { "rate": 2.0 } })).unwrap();
    s.execute("label.set", &json!({ "id": "0:vanished", "set": { "dx": 5.0 } })).unwrap();
    let (shots, labels) = lythos_engine::cmd::scene::problems(s.doc().unwrap());
    assert_eq!((shots, labels), (vec!["gone".to_owned()], vec!["0:vanished".to_owned()]));
    s.execute("stage.prune", &json!({ "shots": ["gone"], "labels": ["0:vanished"] })).unwrap();
    assert_eq!(lythos_engine::cmd::scene::problems(s.doc().unwrap()), (vec![], vec![]));
    assert!(s.execute("stage.prune", &json!({})).is_err());
}

#[test]
fn hide_toggles_and_undoes_and_a_tag_is_renamed_with_block_text() {
    let mut s = opened();
    let hidden =
        |s: &Session, k: &str| stage(s).shots.and_then(|m| m.get(k).and_then(|o| o.hidden)).unwrap_or(false);
    s.execute("shot.hide", &json!({ "key": "k3" })).unwrap();
    assert!(hidden(&s, "k3"));
    s.execute("shot.hide", &json!({ "key": "k3" })).unwrap();
    assert!(!hidden(&s, "k3"));
    s.execute("shot.hide", &json!({ "key": "k3" })).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!hidden(&s, "k3"));
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 0 }, "html": "Context" })).unwrap();
    assert_eq!(s.doc().unwrap().text().unwrap().slides[6].blocks[0].tag.as_deref(), Some("Context"));
}

#[test]
fn a_3d_object_is_removed_and_restored_and_unknown_names_are_refused() {
    let mut s = opened();
    assert!(s.execute("scene.remove_object", &json!({ "name": "nope" })).is_err());
    s.execute("scene.remove_object", &json!({ "name": "st" })).unwrap();
    assert_eq!(stage(&s).removed, Some(vec!["st".to_owned()]));
    s.execute("scene.restore_object", &json!({ "name": "st" })).unwrap();
    assert_eq!(stage(&s).removed, None);
}

#[test]
fn joining_a_slide_drops_its_card_text_and_undo_restores_it() {
    let mut s = opened();
    let slides = |s: &Session| s.doc().unwrap().text().unwrap().slides.len();
    let before = slides(&s);
    assert!(s.execute("shot.join", &json!({ "key": "k0" })).is_err(), "the first slide has nothing before it");
    s.execute("shot.join", &json!({ "key": "k8" })).unwrap();
    assert_eq!(slides(&s), before - 1);
    assert_eq!(stage(&s).shots.and_then(|m| m.get("k8").and_then(|o| o.same)), Some(true));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(slides(&s), before);
}

#[test]
fn camera_path_replaces_the_whole_camera_without_sampling_and_is_one_undo_step() {
    let mut s = opened();
    let before = steps(&mut s);
    s.execute(
        "camera.path",
        &json!({ "key": "k6", "keys": [
            { "t": 10.0, "pos": [1.0, 2.0, 30.0], "target": [0.0, 0.0, 0.0] },
            { "t": 0.0, "pos": [2.0, 3.0, 40.0], "target": [0.0, 0.0, 0.0] } ], "shift": 0.2 }),
    )
    .unwrap();
    assert_eq!(steps(&mut s), before + 1);
    let o = stage(&s).shots.unwrap()["k6"].clone();
    let cam = o.cam.unwrap();
    assert_eq!(cam.mode, "keys");
    assert_eq!(cam.drift, None, "no authored drift carries over");
    assert_eq!(cam.keys.unwrap().iter().map(|k| k.t).collect::<Vec<_>>(), [0.0, 10.0], "sorted by time");
    assert_eq!(o.shift, Some(0.2));
    s.execute(
        "camera.path",
        &json!({ "key": "k6", "keys": [{ "t": 0.0, "pos": [0.0, 0.0, 20.0], "target": [0.0, 0.0, 0.0] }] }),
    )
    .unwrap();
    assert_eq!(stage(&s).shots.unwrap()["k6"].shift, Some(0.2));
    assert!(s.execute("camera.path", &json!({ "key": "k6", "keys": [] })).is_err());
    assert!(
        s.execute(
            "camera.path",
            &json!({ "key": "k6", "keys": [{ "t": 0.0, "pos": [0.0, 0.0], "target": [0.0, 0.0, 0.0] }] })
        )
        .is_err()
    );
    assert!(s.execute("camera.path", &json!({ "key": "k6", "keys": [{ "t": 1.0, "pos": [0.0, 0.0, 0.0], "target": [1.0, 1.0, 1.0] }, { "t": 1.01, "pos": [0.0, 0.0, 0.0], "target": [1.0, 1.0, 1.0] }] })).is_err());
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(stage(&s).shots.is_none_or(|m| m.get("k6").is_none_or(|o| o.cam.is_none())));
}

#[test]
fn delete_on_a_selected_label_hides_an_authored_one_and_removes_an_added_one() {
    let mut s = opened();
    let select = |s: &mut Session, id: &str| {
        s.execute("select.set", &json!({ "targets": [{ "kind": "label", "id": id }] })).unwrap()
    };
    select(&mut s, "0:support");
    s.execute("edit.delete", &json!({})).unwrap();
    assert_eq!(stage(&s).labels.unwrap()["0:support"].hidden, Some(true));
    assert!(s.doc().unwrap().selection.targets.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(stage(&s).labels.is_none());

    let id =
        s.execute("label.add", &json!({ "text": "n", "group": "st", "local": [0.0, 0.0, 0.0] })).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
    select(&mut s, &id);
    s.execute("edit.delete", &json!({})).unwrap();
    assert!(stage(&s).add_labels.is_none_or(|l| l.is_empty()));

    let blocks = |s: &Session| s.doc().unwrap().text().unwrap().slides[6].blocks.len();
    let n = blocks(&s);
    let mixed = json!({ "targets": [{ "kind": "block", "slide": 6, "block": 0 }, { "kind": "label", "id": "0:support" }] });
    s.execute("select.set", &mixed).unwrap();
    s.execute("edit.cut", &json!({})).unwrap();
    assert_eq!(blocks(&s), n - 1);
    assert_eq!(s.clipboard.as_ref().unwrap().blocks.len(), 1);
    assert!(stage(&s).labels.is_none(), "cut must leave the uncopied label alone");
    s.execute("edit.undo", &json!({})).unwrap();

    s.execute("select.set", &mixed).unwrap();
    s.execute("edit.delete", &json!({})).unwrap();
    assert_eq!(blocks(&s), n - 1);
    assert_eq!(stage(&s).labels.unwrap()["0:support"].hidden, Some(true));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(blocks(&s), n);
    assert!(stage(&s).labels.is_none());

    s.execute("select.set", &json!({ "targets": [{ "kind": "scene" }] })).unwrap();
    s.execute("edit.delete", &json!({})).unwrap();
}

#[test]
fn a_new_slide_from_a_layout_is_dressed_like_the_deck_and_becomes_current() {
    let mut s = opened();
    let uid = s.doc().unwrap().uid;
    s.stage_nav(uid, 2);
    let t = s.doc().unwrap().text().unwrap();
    let texts: Vec<(usize, usize)> = t
        .slides
        .iter()
        .enumerate()
        .flat_map(|(i, sl)| {
            sl.blocks.iter().enumerate().filter(|(_, b)| b.text.is_some()).map(move |(j, _)| (i, j))
        })
        .collect();
    let title = t
        .slides
        .iter()
        .enumerate()
        .find_map(|(i, sl)| sl.blocks.iter().position(|b| b.title.is_some()).map(|j| (i, j)))
        .unwrap();
    for (slide, block) in texts {
        s.execute(
            "block.style",
            &json!({ "target": { "slide": slide, "block": block }, "set": { "color": "#123456" } }),
        )
        .unwrap();
    }
    s.execute(
        "block.style",
        &json!({ "target": { "slide": title.0, "block": title.1 }, "set": { "color": "#654321" } }),
    )
    .unwrap();
    let shots_before = s.doc().unwrap().live.shots.len();

    s.execute("shot.new", &json!({ "layout": "columns" })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!((d.live.cur, d.live.shots.len()), (3, shots_before + 1), "the new slide is listed and current");
    let slide = &d.text().unwrap().slides[d.live.shots[3].card];
    assert_eq!(slide.layout, "lt cols");
    let texts: Vec<_> = slide.blocks.iter().filter(|b| b.text.is_some()).collect();
    assert_eq!(texts.len(), 2);
    assert!(
        texts
            .iter()
            .all(|b| b.style.as_ref().and_then(|st| st.get("color")).map(String::as_str) == Some("#123456")),
        "the usual look is taken up"
    );
    let heading = slide.blocks.iter().find(|b| b.title.is_some()).unwrap();
    assert!(heading.style.is_none(), "a look only one title has is not");

    let card = d.live.shots[3].card;
    s.execute("card.layout", &json!({ "slide": card, "anchor": "bottom-left" })).unwrap();
    assert_eq!(s.doc().unwrap().text().unwrap().slides[card].layout, "lb cols");

    for (id, _) in lythos_engine::cmd::scene::LAYOUTS {
        s.execute("shot.new", &json!({ "layout": id })).unwrap();
    }
    assert!(s.execute("shot.new", &json!({ "layout": "nonsense" })).is_err());
}

#[test]
fn slides_can_be_copied_cut_pasted_and_handled_several_at_once() {
    let mut s = opened();
    let slides = |s: &Session| s.doc().unwrap().text().unwrap().slides.clone();
    let title = |sl: &lythos_model::Slide| {
        serde_json::to_string(&sl.blocks.iter().map(|b| (&b.title, &b.text, &b.html)).collect::<Vec<_>>()).unwrap()
    };
    let before = slides(&s);
    let n = before.len();
    let text =
        s.execute("shot.copy", &json!({ "keys": ["k8", "k9"] })).unwrap()["text"].as_str().unwrap().to_owned();
    assert_eq!(slides(&s), before);
    let made = s.execute("shot.paste", &json!({ "after": "k12" })).unwrap();
    let made: Vec<&str> = made["keys"].as_array().unwrap().iter().map(|k| k.as_str().unwrap()).collect();
    assert_eq!(made.len(), 2);
    assert_eq!(slides(&s).len(), n + 2);
    let order = stage(&s).order.unwrap();
    let at = order.iter().position(|k| k == "k12").unwrap();
    assert_eq!(&order[at + 1..at + 3], &made);
    assert_eq!(stage(&s).shots.unwrap()[made[0]].base.as_deref(), Some("k8"), "it shows the same scene");
    assert_eq!(title(&slides(&s)[12]), title(&before[7]));

    s.execute("shot.cut", &json!({ "keys": made })).unwrap();
    assert_eq!(slides(&s).len(), n);
    let again = s.execute("shot.paste", &json!({})).unwrap();
    assert_eq!(again["keys"].as_array().unwrap().len(), 2);
    assert_eq!(slides(&s).len(), n + 2);
    s.execute("shot.delete", &json!({ "keys": again["keys"] })).unwrap();
    assert_eq!(slides(&s).len(), n);

    s.execute("shot.move", &json!({ "keys": ["k20", "k22"], "to": 0 })).unwrap();
    assert_eq!(stage(&s).order.unwrap()[..2], ["k20", "k22"]);
    assert_eq!((title(&slides(&s)[0]), title(&slides(&s)[1])), (title(&before[19]), title(&before[21])));
    s.execute("shot.hide", &json!({ "keys": ["k20", "k22"] })).unwrap();
    assert!(["k20", "k22"].iter().all(|k| stage(&s).shots.unwrap()[*k].hidden == Some(true)));
    s.execute("shot.duplicate", &json!({ "keys": ["k20", "k22"] })).unwrap();
    assert_eq!(slides(&s).len(), n + 2);

    let mut other = Session::new();
    other.execute("file.new", &json!({})).unwrap();
    let uid = other.doc().unwrap().uid;
    let intro = ShotInfo { key: "intro".into(), poster: 7.0, ..Default::default() };
    other.stage_ready(uid, vec![intro], 3, vec![]);
    other.stage_nav(uid, 0);
    other.execute("shot.paste", &json!({ "text": text })).unwrap();
    assert_eq!(slides(&other).len(), 3);
    let st = stage(&other);
    assert!(
        st.order.unwrap()[1..].iter().all(|k| st.shots.as_ref().unwrap()[k].base.as_deref() == Some("$empty"))
    );
    assert!(other.execute("shot.paste", &json!({ "text": "hello" })).is_err());
}

#[test]
fn typed_camera_previews_and_json_commits_share_one_plan() {
    use lythos_engine::EngineError;
    use lythos_engine::cmd::scene::CameraEdit;
    let mut typed = opened();
    let mut legacy = Session::new();
    legacy.add_document(typed.doc().unwrap().clone());
    let p = json!({"op":"orbit","key":"k6","authored":authored(),"playhead":2.5,"dx":52.0,"dy":12.0});
    let edit = CameraEdit::decode(&p).unwrap();
    let context = typed.doc().unwrap().context();
    let before = super::observe(&typed);
    let expected = edit.preview(&typed).unwrap();
    for _ in 0..8 {
        assert_eq!(edit.preview(&typed).unwrap(), expected);
    }
    assert_eq!(super::observe(&typed), before);
    let result = typed.execute_typed(context, edit.clone()).unwrap();
    assert_eq!(legacy.execute("camera.edit", &p).unwrap(), result);
    let cam = stage(&typed).shots.unwrap()["k6"].cam.clone().unwrap();
    let keys = cam.keys.unwrap();
    let k = &keys[result["index"].as_u64().unwrap() as usize];
    assert_eq!((k.pos, k.target, cam.fov.unwrap_or(38.0)), expected);
    assert_eq!(typed.doc().unwrap().history().undo.len(), 1);
    assert_eq!(typed.doc().unwrap().history().undo.last().unwrap().label, "Edit camera");
    assert_eq!(typed.doc().unwrap().stage(), legacy.doc().unwrap().stage());
    assert_eq!(typed.doc().unwrap().selection, legacy.doc().unwrap().selection);
    assert_eq!(typed.pending_requests(), legacy.pending_requests());
    let after = super::observe(&typed);
    assert!(matches!(typed.execute_typed(context, edit), Err(EngineError::Stale)));
    assert!(typed.execute("camera.edit", &json!({"op":"set","key":"k6","index":999,"pos":[1,2,3]})).is_err());
    assert_eq!(super::observe(&typed), after);
}

#[test]
fn stale_script_listing_cannot_redirect_a_delete_after_the_new_page_is_ready() {
    let mut s = three_cards();
    let uid = s.doc().unwrap().uid;
    let old = s.doc().unwrap().live.shots.clone();
    s.execute("archive.remove", &json!({"member":"stage.json"})).unwrap();
    assert!(s.stage_ready(uid, old.clone(), 2, vec![]));
    let mut current = old.clone();
    current[0].key = "second".into();
    current[1].key = "intro".into();
    let script = lythos_engine::cmd::base64_encode(b"play([second, intro, last]);");
    s.execute("archive.replace", &json!({"member":"shots.js","base64":script})).unwrap();
    assert!(s.doc().unwrap().live.shots.is_empty());
    assert!(s.stage_ready(uid, current, 2, vec![]));
    assert!(!s.stage_ready(uid, old, 2, vec![]));
    s.execute("shot.delete", &json!({"key":"intro"})).unwrap();
    let slides = &s.doc().unwrap().text().unwrap().slides;
    assert_eq!(slides.len(), 2);
    assert_eq!(slides[0].blocks[0].title.as_deref(), Some("intro"));
    assert_eq!(slides[1].blocks[0].title.as_deref(), Some("last"));
}

#[test]
fn added_labels_share_overrides_and_keep_required_fields() {
    let mut s = opened();
    let id = s.execute("label.add", &json!({"group":"st","local":[0,1,0]})).unwrap()["id"].clone();
    s.execute("label.set", &json!({"id":id,"set":{"dx":9,"dy":-2,"hidden":true}})).unwrap();
    let saved = stage(&s);
    let o = &saved.labels.as_ref().unwrap()[id.as_str().unwrap()];
    assert_eq!((o.dx, o.dy, o.hidden), (Some(9.0), Some(-2.0), Some(true)));
    for field in ["id", "text", "group", "local"] {
        assert!(s.execute("label.set", &json!({"id":id,"strict":true,"set":{"dx":0},"unset":[field]})).is_err());
    }
    assert!(s.execute("label.set", &json!({"id":id,"set":{"text":42}})).is_err());
    assert_eq!(stage(&s), saved);
    s.execute("label.delete", &json!({"id":id})).unwrap();
    assert!(stage(&s).labels.is_none());
}

#[test]
fn camera_path_rejects_overflow_without_writing_nulls() {
    let mut s = opened();
    let before = super::observe(&s);
    for field in ["t", "pos", "target"] {
        let mut key = json!({"t":0,"pos":[1,2,3],"target":[0,0,0]});
        key[field] = if field == "t" { json!(1e306) } else { json!([1e306, 0, 0]) };
        assert!(s.execute("camera.path", &json!({"keys":[key]})).is_err());
        assert_eq!(super::observe(&s), before);
    }
}
