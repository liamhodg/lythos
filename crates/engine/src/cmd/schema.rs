//! The compatibility adapters accept both flat and nested block selectors.
//! Clients see the same schema on either automation transport.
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
        "select.set" => {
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
        "export.folder" => json!({"type":"object","properties":{"to":{"type":"string"},"confirmed":{"type":"boolean","default":false}},
            "required":["to"],"examples":[{"to":"presentation"}]}),
        "export.zip" | "export.html" => {
            let to = if id == "export.zip" { "presentation.zip" } else { "presentation.html" };
            json!({"type":"object","properties":{"to":{"type":"string"}},"required":["to"],"examples":[{"to":to}]})
        }
        "insert.equation" => json!({"type":"object","properties":{"slide":index},"examples":[{"slide":0}]}),
        "equation.convert_all" | "deck.macros" => {
            let mut schema =
                json!({"type":"object","properties":{"renders":{"type":"object","additionalProperties":{"type":"string"}}},"examples":[{}]});
            if id == "deck.macros" {
                schema["required"] = json!(["macros"]);
                schema["properties"]["macros"] = json!({"type":["object","null"],"additionalProperties":{"type":"string"}});
                schema["examples"] = json!([{"macros":null}]);
            }
            schema
        }
        _ if id.starts_with("archive.") || id.starts_with("file.") => {
            file(id).unwrap_or_else(|| json!({"type":"object","additionalProperties":true}))
        }
        _ => block(id).unwrap_or_else(|| json!({"type":"object","additionalProperties":true})),
    }
}

fn block(id: &str) -> Option<Value> {
    let index = json!({"type":"integer","minimum":0});
    let block = json!({"oneOf":[index,{"type":"string"}]});
    let target = json!({"type":"object","required":["slide","block"],"properties":{"slide":index,"block":block}});
    let mut schema = json!({"type":"object","properties":{"target":target,"slide":index,"block":block},
        "examples":[{"target":{"slide":0,"block":0}}]});
    if (id.starts_with("block.") && id != "block.tex") || id == "format.paint" {
        schema["anyOf"] = json!([{"required":["target"]},{"required":["slide","block"]}]);
    } else {
        schema["dependentRequired"] = json!({"slide":["block"],"block":["slide"]});
    }
    let (key, ty, example, required) = match id {
        "equation.convert" => return Some(schema),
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
            schema["properties"]["strict"] = json!({"type":"boolean","default":false});
            schema["properties"]["unset"] = json!({"type":"array","items":{"type":"string"}});
            schema["allOf"] = json!([{"anyOf":[{"required":["set"]},{"required":["unset"]}]}]);
            ("set", json!({"type":"object","additionalProperties":{"type":["number","string"]}}), json!({"color":"red"}), false)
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
            ("from", target, json!({"slide":0,"block":1}), true)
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
