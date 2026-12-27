use crate::Action;
use serde_json::{Value, json};

pub(super) fn input(id: &str) -> Value {
    if Action::from_id(id).is_some() {
        return json!({"type":"object","properties":{},"examples":[{}]});
    }
    let index = json!({"type":"integer","minimum":0});
    match id {
        "file.save" | "file.save_as" => crate::save::SaveRequest::schema(),
        "block.text" => super::block::SetBlockText::schema(),
        "camera.edit" => super::scene::CameraEdit::schema(),
        "nav.goto" => json!({"type":"object","properties":{"shot":{"oneOf":[index,{"type":"string"}]},"travel":{"type":"boolean","default":true}},
            "required":["shot"],"examples":[{"shot":0,"travel":false},{"shot":"intro"}]}),
        "time.set" => json!({"type":"object","properties":{"t":{"type":"number","minimum":0}},"required":["t"],"examples":[{"t":2.5}]}),
        "inspect.shot" => json!({"type":"object","properties":{"shot":index},"examples":[{},{"shot":0}]}),
        "select.set" => select_schema(&index),
        "export.folder" => json!({"type":"object","properties":{"to":{"type":"string"},"confirmed":{"type":"boolean","default":false}},
            "required":["to"],"examples":[{"to":"presentation"}]}),
        "export.zip" | "export.html" => {
            let to = if id == "export.zip" { "presentation.zip" } else { "presentation.html" };
            json!({"type":"object","properties":{"to":{"type":"string"}},"required":["to"],"examples":[{"to":to}]})
        }
        "insert.equation" => json!({"type":"object","properties":{"slide":index,"free":{"type":"boolean","default":false}},"examples":[{"slide":0}]}),
        "equation.convert_all" | "deck.macros" => equation_batch_schema(id),
        _ => file(id)
            .or_else(|| block(id))
            .or_else(|| layout(id))
            .or_else(|| scene(id))
            .unwrap_or_else(|| json!({"type":"object","additionalProperties":true})),
    }
}

fn select_schema(index: &Value) -> Value {
    let item = json!({"type":"object","properties":{"slide":index,"block":index,"id":{"type":"string"},"kind":{"type":"string"}},
    "required":["kind"],"oneOf":[
        {"properties":{"kind":{"const":"block"}},"required":["slide","block"]},
        {"properties":{"kind":{"const":"label"}},"required":["id"]},
        {"properties":{"kind":{"const":"card"}},"required":["slide"]},
        {"properties":{"kind":{"enum":["scene","inset"]}}}
    ]});
    json!({"type":"object","properties":{"targets":{"type":"array","items":item}},"required":["targets"],
        "examples":[{"targets":[{"kind":"block","slide":0,"block":0}]}]})
}

fn equation_batch_schema(id: &str) -> Value {
    let mut schema = json!({"type":"object","properties":{"renders":{"type":"object","additionalProperties":{"type":"string"}}},"examples":[{}]});
    if id == "deck.macros" {
        schema["required"] = json!(["macros"]);
        schema["properties"]["macros"] = json!({"type":["object","null"],"additionalProperties":{"type":"string"}});
        schema["examples"] = json!([{"macros":null}]);
    }
    schema
}

fn target_schema() -> Value {
    let index = json!({"type":"integer","minimum":0});
    let block = json!({"oneOf":[index,{"type":"string"}]});
    json!({"type":"object","required":["slide","block"],"properties":{"slide":index,"block":block}})
}

fn targeted_base(require_target: bool) -> Value {
    let index = json!({"type":"integer","minimum":0});
    let block = json!({"oneOf":[index,{"type":"string"}]});
    let mut schema = json!({"type":"object","properties":{"target":target_schema(),"slide":index,"block":block},
        "examples":[{"target":{"slide":0,"block":0}}]});
    if require_target {
        schema["anyOf"] = json!([{"required":["target"]},{"required":["slide","block"]}]);
    } else {
        schema["dependentRequired"] = json!({"slide":["block"],"block":["slide"]});
    }
    schema
}

fn style_patch_props(schema: &mut Value) {
    schema["properties"]["set"] = json!({"type":"object","additionalProperties":{"type":["number","string"]}});
    schema["properties"]["unset"] = json!({"type":"array","items":{"type":"string"}});
    schema["properties"]["strict"] = json!({"type":"boolean","default":false});
}

fn block(id: &str) -> Option<Value> {
    let require_target = (id.starts_with("block.") && id != "block.tex") || id == "format.paint";
    let mut schema = targeted_base(require_target);
    let (key, ty, example, required) = match id {
        "equation.convert" | "block.convert_labels" => return Some(schema),
        "block.tex" => {
            schema["properties"]["html"] = json!({"type":"string"});
            for flag in ["display", "keep_html", "coalesce"] {
                schema["properties"][flag] = json!({"type":"boolean"});
            }
            schema["examples"][0]["html"] = json!("<span>x</span>");
            ("tex", json!({"type":"string"}), json!("x"), true)
        }
        "block.html" => ("html", json!({"type":"string","description":"HTML, at most 262144 UTF-8 bytes"}), json!("<p>Caption</p>"), true),
        "block.kind" => ("kind", json!({"enum":["tag","title","text","html"]}), json!("title"), true),
        "block.hidden" => ("value", json!({"type":"boolean"}), json!(true), true),
        "block.cls" => {
            ("value", json!({"type":["string","null"],"description":"Space-separated CSS class names or null to clear"}), json!("heading"), true)
        }
        "block.style" => {
            style_patch_props(&mut schema);
            schema["allOf"] = json!([{"anyOf":[{"required":["set"]},{"required":["unset"]}]}]);
            schema["examples"][0]["set"] = json!({"color":"red"});
            return Some(schema);
        }
        "block.part" => {
            style_patch_props(&mut schema);
            schema["properties"]["text"] = json!({"type":"string"});
            schema["properties"]["nth"] = json!({"type":"integer","minimum":0});
            schema["properties"]["element"] = json!({"type":"integer","minimum":0});
            schema["allOf"] = json!([{"anyOf":[{"required":["set"]},{"required":["unset"]}]}]);
            schema["examples"][0]["text"] = json!("key term");
            schema["examples"][0]["set"] = json!({"color":"red"});
            return Some(schema);
        }
        "format.bold" | "format.italic" | "format.strike" | "format.underline" | "format.sup" | "format.sub" | "format.maths"
        | "format.smallcaps" | "format.clear" => return Some(schema),
        "format.grow" | "format.shrink" => ("from", json!({"type":"number"}), json!(20), false),
        "format.font" => ("family", json!({"type":"string"}), json!("Arial"), true),
        "format.size" => ("px", json!({"type":"number","minimum":6,"maximum":400}), json!(20), true),
        "format.align" => ("value", json!({"enum":["left","center","right"]}), json!("center"), true),
        "format.balance" => ("value", json!({"type":"boolean"}), json!(true), false),
        "format.line_height" => ("value", json!({"type":"number","minimum":0.5,"maximum":4}), json!(1.2), true),
        "format.colour" => ("value", json!({"type":"string"}), json!("#345678"), true),
        "format.paint" => {
            schema["properties"]["look"] = json!({"type":"object"});
            ("from", target_schema(), json!({"slide":0,"block":1}), true)
        }
        _ => return None,
    };
    schema["properties"][key] = ty;
    schema["examples"][0][key] = example;
    if required {
        schema["required"] = json!([key]);
    }
    Some(schema)
}

fn layout(id: &str) -> Option<Value> {
    let index = json!({"type":"integer","minimum":0});
    let box_obj = json!({"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"},"w":{"type":"number"}},"required":["x","y","w"]});
    let box_opt = json!({"oneOf":[box_obj,{"type":"null"}]});
    Some(match id {
        "card.layout" => json!({"type":"object","properties":{"slide":index,
            "anchor":{"enum":["top-left","bottom-left","centre","bottom-right","top-right","side","bottom-bar"]},
            "width":{"enum":["normal","narrow","small"]}},"required":["anchor"],"examples":[{"anchor":"top-left"}]}),
        "card.box" => json!({"type":"object","properties":{"slide":index,
            "box":{"oneOf":[{"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"},"w":{"type":"number"}}},{"type":"null"}]}},
            "required":["box"],"examples":[{"box":{"x":4,"y":6,"w":40}}]}),
        "card.notes" => {
            json!({"type":"object","properties":{"slide":index,"text":{"type":"string"}},"required":["text"],"examples":[{"text":"Speak slowly"}]})
        }
        "block.insert" => json!({"type":"object","properties":{"slide":index,"at":index,"block":{"type":"object"},"free":{"type":"boolean"}},
            "required":["block"],"examples":[{"block":{"text":"New paragraph"}}]}),
        "block.delete" => json!({"type":"object","properties":{"targets":{"type":"array","items":target_schema()}},
            "required":["targets"],"examples":[{"targets":[{"slide":0,"block":0}]}]}),
        "block.boxes" => json!({"type":"object","properties":{"items":{"type":"array","items":{"type":"object","required":["target","box"],
            "properties":{"target":target_schema(),"box":box_obj}}}},"required":["items"],
            "examples":[{"items":[{"target":{"slide":0,"block":0},"box":{"x":10,"y":10,"w":30}}]}]}),
        "insert.text" => json!({"type":"object","properties":{"slide":index,"kind":{"enum":["tag","title","text"]},"free":{"type":"boolean"}},
            "required":["kind"],"examples":[{"kind":"text"}]}),
        "insert.picture" => json!({"type":"object","properties":{"slide":index,"from":{"type":"string"},"base64":{"type":"string"},
            "member":{"type":"string"},"name":{"type":"string"},"free":{"type":"boolean","default":true},"as_is":{"type":"boolean"}},
            "anyOf":[{"required":["from"]},{"required":["base64"]},{"required":["member"]}],"examples":[{"member":"media/plot.png"}]}),
        "insert.box" => json!({"type":"object","properties":{"slide":index,"free":{"type":"boolean"},
            "kind":{"enum":["thmb","box","stats","nums","feat","xg","papers","tbl","code","dl","leg","venue"]}},
            "required":["kind"],"examples":[{"kind":"box"}]}),
        "font.add" => {
            json!({"type":"object","properties":{"from":{"type":"string"},"base64":{"type":"string"},"name":{"type":"string"},"family":{"type":"string"}},
            "anyOf":[{"required":["from"]},{"required":["base64"]}],"examples":[{"from":"Inter.woff2"}]})
        }
        "edit.paste" => json!({"type":"object","properties":{"text":{"type":"string"}},"examples":[{}]}),
        _ => return layout_targeted(id, &index, &box_opt),
    })
}

fn layout_targeted(id: &str, index: &Value, box_opt: &Value) -> Option<Value> {
    let mut schema = targeted_base(id != "insert.link");
    match id {
        "block.move" => {
            schema["properties"]["to"] = index.clone();
            schema["required"] = json!(["to"]);
            schema["examples"][0]["to"] = json!(1);
        }
        "block.box" => {
            schema["properties"]["box"] = box_opt.clone();
            schema["required"] = json!(["box"]);
            schema["examples"][0]["box"] = json!({"x":10,"y":10,"w":30});
        }
        "block.place" => {
            schema["properties"]["box"] = box_opt.clone();
            style_patch_props(&mut schema);
            schema["examples"][0]["box"] = json!({"x":10,"y":10,"w":30});
        }
        "block.alt" => {
            schema["properties"]["text"] = json!({"type":"string"});
            schema["required"] = json!(["text"]);
            schema["examples"][0]["text"] = json!("Diagram");
        }
        "block.img_replace" => {
            schema["properties"]["from"] = json!({"type":"string"});
            schema["properties"]["base64"] = json!({"type":"string"});
            schema["properties"]["name"] = json!({"type":"string"});
            schema["allOf"] = json!([{"anyOf":[{"required":["from"]},{"required":["base64"]}]}]);
            schema["examples"][0]["from"] = json!("figure.png");
        }
        "insert.link" => {
            schema["properties"]["href"] = json!({"type":"string"});
            schema["required"] = json!(["href"]);
            schema["examples"][0]["href"] = json!("https://example.com");
        }
        "box.set" => {
            schema["properties"]["prop"] = json!({"enum":["fill","outline","outlineWidth","radius","shadow","padding"]});
            schema["properties"]["value"] = json!({"type":["string","number","boolean","null"]});
            schema["required"] = json!(["prop", "value"]);
            schema["examples"][0]["prop"] = json!("radius");
            schema["examples"][0]["value"] = json!(12);
        }
        "box.item_add" => {}
        "box.item_remove" => {
            schema["properties"]["index"] = index.clone();
        }
        "box.item_move" => {
            schema["properties"]["index"] = index.clone();
            schema["properties"]["to"] = index.clone();
            schema["required"] = json!(["index", "to"]);
            schema["examples"][0]["index"] = json!(0);
            schema["examples"][0]["to"] = json!(1);
        }
        _ => return None,
    }
    Some(schema)
}

fn scene(id: &str) -> Option<Value> {
    let string = json!({"type":"string"});
    let vec3 = json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3});
    let index = json!({"type":"integer","minimum":0});
    Some(match id {
        "scene.speed" => json!({"type":"object","properties":{"value":{"oneOf":[{"type":"number","minimum":0.25,"maximum":3.0},{"type":"null"}]}},
            "required":["value"],"examples":[{"value":1.0}]}),
        "shot.set" => json!({"type":"object","properties":{"key":string,"set":{"type":"object"},"unset":{"type":"array","items":string},
            "strict":{"type":"boolean","default":false}},"anyOf":[{"required":["set"]},{"required":["unset"]}],
            "examples":[{"set":{"still":true}}]}),
        "camera.path" => {
            let key = json!({"type":"object","required":["t","pos","target"],"properties":{"t":{"type":"number","minimum":0},
                "pos":vec3,"target":vec3,"ease":{"enum":["smooth","linear"]}}});
            json!({"type":"object","properties":{"key":string,"keys":{"type":"array","items":key,"minItems":1,"maxItems":32},
                "fov":{"type":"number"},"shift":{"type":"number"},"shiftY":{"type":"number"}},"required":["keys"],
                "examples":[{"keys":[{"t":0,"pos":[0,2,10],"target":[0,0,0]}]}]})
        }
        "camera.reset" | "shot.join" => json!({"type":"object","properties":{"key":string},"examples":[{}]}),
        "label.set" => json!({"type":"object","properties":{"id":string,"set":{"type":"object"},"unset":{"type":"array","items":string},
            "strict":{"type":"boolean","default":false}},"required":["id"],"examples":[{"id":"L0","set":{"hidden":false}}]}),
        "label.text" => json!({"type":"object","properties":{"text":string,"value":string},"required":["text","value"],
            "examples":[{"text":"Old","value":"New"}]}),
        "label.add" => json!({"type":"object","properties":{"text":string,"group":string,"local":vec3,"on":{"type":"array","items":string},
            "cls":string,"big":{"type":"boolean"},"delay":{"type":"number"}},"required":["group","local"],
            "examples":[{"group":"studio","local":[0,1,0]}]}),
        "label.delete" => json!({"type":"object","properties":{"id":string},"required":["id"],"examples":[{"id":"L0"}]}),
        "shot.new" => json!({"type":"object","properties":{"base":string,
            "layout":{"enum":["title","content","columns","section","centred","title-only","blank"]}},"examples":[{"layout":"content"}]}),
        "shot.duplicate" | "shot.copy" | "shot.cut" | "shot.delete" => {
            json!({"type":"object","properties":{"key":string,"keys":{"type":"array","items":string}},"examples":[{}]})
        }
        "shot.paste" => json!({"type":"object","properties":{"text":string,"after":string},"examples":[{}]}),
        "scene.remove_object" | "scene.restore_object" => {
            json!({"type":"object","properties":{"name":string},"required":["name"],"examples":[{"name":"mesh"}]})
        }
        "shot.hide" => json!({"type":"object","properties":{"key":string,"keys":{"type":"array","items":string},"hidden":{"type":"boolean"}},
            "examples":[{"hidden":true}]}),
        "shot.move" => json!({"type":"object","properties":{"key":string,"keys":{"type":"array","items":string},"to":index},
            "required":["to"],"examples":[{"to":0}]}),
        "stage.prune" => json!({"type":"object","properties":{"shots":{"type":"array","items":string},"labels":{"type":"array","items":string}},
            "examples":[{}]}),
        "design.camera" => json!({"type":"object","properties":{"move":{"enum":["fly","cut"]}},"required":["move"],"examples":[{"move":"fly"}]}),
        "design.var" => json!({"type":"object","properties":{"name":string,"value":{"type":["string","null"]}},
            "required":["name","value"],"examples":[{"name":"--accent","value":"#b3301a"}]}),
        "design.style" => {
            json!({"type":"object","properties":{"selector":string,"set":{"type":"object","additionalProperties":{"type":["number","string"]}},
            "unset":{"type":"array","items":string},"strict":{"type":"boolean","default":false}},
            "required":["selector"],"anyOf":[{"required":["set"]},{"required":["unset"]}],
            "examples":[{"selector":".h","set":{"color":"#111"}}]})
        }
        _ => return None,
    })
}

fn file(id: &str) -> Option<Value> {
    let string = json!({"type":"string"});
    let theme_ids: Vec<_> = lythos_web::THEMES.iter().map(|theme| theme.id).chain(["blank"]).collect();
    let mut member = json!({"type":"object","required":["member"],"properties":{"member":string,"from":string,"base64":string},
        "examples":[{"member":"notes.txt","base64":"aGk="}]});
    Some(match id {
        "file.new" => {
            json!({"type":"object","properties":{"template":{"oneOf":[{"enum":theme_ids},{"type":"object","required":["from"],"properties":{"from":string}},{"type":"null"}]}},"examples":[{},{"template":"harbour"}]})
        }
        "file.open" => json!({"type":"object","properties":{"path":string},"required":["path"],"examples":[{"path":"deck.lys"}]}),
        "file.recover" => {
            json!({"type":"object","properties":{"file":string,"original":string},"required":["file"],"examples":[{"file":"backup.lys"}]})
        }
        "deck.title" => json!({"type":"object","properties":{"title":string},"required":["title"],"examples":[{"title":"My Talk"}]}),
        "deck.page_size" => {
            json!({"type":"object","properties":{"size":{"enum":["16:9","16:10","4:3"]}},"required":["size"],"examples":[{"size":"16:9"}]})
        }
        "archive.add" => member,
        "archive.replace" => {
            member["anyOf"] = json!([{"required":["from"]},{"required":["base64"]}]);
            member
        }
        "archive.extract" => {
            json!({"type":"object","required":["member","to"],"properties":{"member":string,"to":string},"examples":[{"member":"index.html","to":"page.html"}]})
        }
        "archive.remove" => json!({"type":"object","required":["member"],"properties":{"member":string},"examples":[{"member":"notes.txt"}]}),
        "archive.apply" => {
            member["properties"]["remove"] = json!({"type":"boolean"});
            member["not"] = json!({"anyOf":[{"required":["from","base64"]},{"required":["remove"],"properties":{"remove":{"const":true}},"anyOf":[{"required":["from"]},{"required":["base64"]}]}]});
            let n = json!({"type":"integer","minimum":0});
            let expected = json!({"type":"object","required":["document","revision"],"properties":{"document":n,"revision":n}});
            json!({"type":"object","properties":{"files":{"type":"array","items":member},"expected":expected},"required":["files"],"examples":[{"files":[{"member":"notes.txt","base64":"aGk="}]}]})
        }
        _ => return None,
    })
}
