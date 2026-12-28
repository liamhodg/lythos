//! Produce real standalone files for tools/offline.cjs.
use lythos_engine::{Session, cmd::base64_encode};
use serde_json::json;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(std::env::args_os().nth(1).ok_or("provide an output directory")?);
    std::fs::create_dir_all(&dir)?;
    for name in [
        "parchment",
        "harbour",
        "pinboard",
        "marigold",
        "bookends",
        "first",
        "all",
        "group",
        "speed",
        "malformed",
        "missing",
    ] {
        let mut s = Session::new();
        let template = lythos_web::theme(name).map_or("parchment", |_| name);
        s.execute("file.new", &json!({"template":template}))?;
        let stage = match name {
            "first" | "all" | "group" => {
                let text = json!({"slides":[
                    {"slide":1,"layout":"ct","blocks":[{"title":"First card"}]},
                    {"slide":2,"layout":"ct","blocks":[{"title":"Second card"}]}
                ]});
                s.execute(
                    "archive.replace",
                    &json!({"member":"text.json","base64":base64_encode(text.to_string().as_bytes())}),
                )?;
                let order =
                    if name == "group" { vec!["intro", "continued", "second"] } else { vec!["intro", "second"] };
                Some(
                    json!({"lythos":1,"order":order,"shots":{
                        "intro":{"hidden":true}, "continued":{"base":"intro","same":true,"still":true},
                        "second":{"base":"intro","same":false,"hidden":name=="all","still":true}
                    }})
                    .to_string(),
                )
            }
            "speed" => Some(json!({"lythos":1,"speed":1.5}).to_string()),
            "malformed" => Some("{broken".into()),
            "missing" => {
                s.execute("archive.remove", &json!({"member":"text.json"}))?;
                None
            }
            _ => None,
        };
        if let Some(body) = &stage {
            s.execute("archive.add", &json!({"member":"stage.json","base64":base64_encode(body.as_bytes())}))?;
        }
        let path = dir.join(format!("{name}.html"));
        s.execute("export.html", &json!({"to":path}))?;
        s.execute("file.open", &json!({"path":path}))?;
        if let Some(body) = stage {
            assert_eq!(s.doc()?.archive().get("stage.json").ok_or("lost stage")?.bytes.as_ref(), body.as_bytes());
        }
    }
    let mut s = Session::new();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/free-decompression-v3.lys");
    s.execute("file.open", &json!({"path":fixture}))?;
    let original = s.doc()?.archive().clone();
    let path = dir.join("reference.html");
    s.execute("export.html", &json!({"to":path}))?;
    s.execute("file.open", &json!({"path":path}))?;
    for (name, entry) in original.iter() {
        assert_eq!(s.doc()?.archive().get(name).map(|e| &e.bytes), Some(&entry.bytes), "{name}");
    }
    rich_cases(&dir)?;
    template_case(&dir)
}

fn rich_cases(dir: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let katex = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../web/assets/katex.min.js");
    let tex = "x^2+1";
    let output = std::process::Command::new("node")
        .args([
            "-e",
            "process.stdout.write(require(process.argv[1]).renderToString(process.argv[2], {displayMode:true}))",
        ])
        .arg(katex)
        .arg(tex)
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    let html = String::from_utf8(output.stdout)?;
    // Use the Rust evaluator as the oracle for the actual exported JavaScript
    // player. Include a hold, both interpolation modes and drift past the end.
    let camera: lythos_model::CamOverride = serde_json::from_value(json!({
        "mode":"keys","fov":20,"drift":[0.125,-0.5,0.75],
        "keys":[
            {"t":0.25,"pos":[1,2,30],"target":[0,0,0]},
            {"t":1.25,"pos":[5,8,24],"target":[1,2,-3],"ease":"smooth"},
            {"t":4.0,"pos":[-5,9,18],"target":[-2,3,6],"ease":"linear"}
        ]
    }))?;
    let keys = camera.keys.as_deref().ok_or("missing camera keys")?;
    let mut samples = vec![];
    for tick in 0..=48 {
        let t = f64::from(tick) / 8.0;
        let expected =
            lythos_engine::camera::eval(keys, camera.drift.unwrap_or_default(), t).ok_or("empty path")?;
        samples.push(json!({"t":t,"pos":expected.pos,"target":expected.target}));
    }
    std::fs::write(dir.join("camera-samples.json"), serde_json::to_vec(&samples)?)?;
    for theme in ["parchment", "harbour", "pinboard", "marigold", "bookends"] {
        let mut s = Session::new();
        s.execute("file.new", &json!({"template":theme}))?;
        let text = json!({"slides":[
            {"slide":1,"layout":"ct","blocks":[{"title":format!("Study in {theme}")}]},
            {"slide":2,"layout":"ct","blocks":[{"title":"Private notes"}]},
            {"slide":3,"layout":"ct","blocks":[{"title":"Conclusion"}]}
        ]});
        let stage = json!({"lythos":1,"order":["intro","continued","private","last"],"shots":{
            "intro":{"still":true,"cam":camera},
            "continued":{"base":"intro","same":true,"still":true},
            "private":{"base":"intro","same":false,"hidden":true},
            "last":{"base":"intro","same":false,"still":true,"travel":{"dur":0.1}}
        }});
        s.execute(
            "archive.replace",
            &json!({"member":"text.json","base64":base64_encode(text.to_string().as_bytes())}),
        )?;
        s.execute(
            "archive.add",
            &json!({"member":"stage.json","base64":base64_encode(stage.to_string().as_bytes())}),
        )?;
        let picture = s.execute(
            "insert.picture",
            &json!({"slide":0,"name":"dot.png",
            "base64":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="}),
        )?;
        assert_eq!(picture["member"], "media/dot.png");
        let equation = s.execute("insert.equation", &json!({"slide":0}))?;
        s.execute("block.tex", &json!({"target":{"slide":0,"block":equation["block"]},"tex":tex,"html":html}))?;
        let deck = dir.join(format!("rich-{theme}.lys"));
        s.execute("file.save_as", &json!({"path":deck, "overwrite":true}))?;
        let original = s.doc()?.archive().clone();
        s.execute("file.close", &json!({}))?;
        s.execute("file.open", &json!({"path":deck}))?;
        let path = dir.join(format!("rich-{theme}.html"));
        s.execute("export.html", &json!({"to":path}))?;
        s.execute("file.open", &json!({"path":path}))?;
        for (name, entry) in original.iter().filter(|(name, _)| !name.starts_with(".lythos/")) {
            assert_eq!(s.doc()?.archive().get(name).map(|e| &e.bytes), Some(&entry.bytes), "{theme} {name}");
        }
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(
                &s.doc()?.archive().get("stage.json").ok_or("lost stage")?.bytes
            )?,
            stage
        );
    }
    Ok(())
}

// Cross the same boundaries as the desktop editor, then check the actual
// browser's shot list, rich text and CSS resource loading in offline.cjs.
fn template_case(dir: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut s = Session::new();
    s.execute("file.new", &json!({"template":{"from":dir.join("rich-harbour.lys")}}))?;
    let target = json!({"slide":0,"block":0});
    s.execute("block.text", &json!({"target":target,"html":"می\u{200c}روم 👩\u{200d}🔬"}))?;
    s.execute("insert.link", &json!({"target":target,"href":"https://example.org/?a=1&b=2"}))?;
    s.execute("format.bold", &json!({"target":target}))?;
    let html = std::str::from_utf8(&s.doc()?.archive().get("index.html").ok_or("missing page")?.bytes)?
        .replace("</head>", "<link href='styles/theme.css?v=2' rel='stylesheet'></head>")
        .replace(lythos_model::RUNTIME_TAG, "<script defer src='./lythos.js?v=2'></script>");
    let css = r#"@import "nested/extra.css"; body { background-image:url('../media/dot.png?v=1') !important }"#;
    let mut script = br#"// import './old-slide.js';
/* export {gone} from './retired.js'; */
const example = "import('./example.js')";
"#
    .to_vec();
    script.extend_from_slice(&s.doc()?.archive().get("shots.js").ok_or("missing shots")?.bytes);
    let nested = r#":root { --offline-test: url("../../media/dot.png") }"#;
    s.execute(
        "archive.apply",
        &json!({"files":[
            {"member":"index.html","base64":base64_encode(html.as_bytes())},
            {"member":"shots.js","base64":base64_encode(&script)},
            {"member":"styles/theme.css","base64":base64_encode(css.as_bytes())},
            {"member":"styles/nested/extra.css","base64":base64_encode(nested.as_bytes())}
        ]}),
    )?;
    let intro = lythos_engine::ShotInfo { key: "intro".into(), ..Default::default() };
    s.stage_ready(s.doc()?.uid, vec![intro], 2, vec!["studio".into()]);
    let label = s.execute("label.add", &json!({"group":"studio","local":[0,1,0],"text":"Marker"}))?;
    s.execute("label.set", &json!({"id":label["id"],"set":{"dx":9,"dy":-2,"hidden":true}}))?;
    let deck = dir.join("template.lys");
    s.execute("file.save_as", &json!({"path":deck,"overwrite":true}))?;
    s.execute("file.open", &json!({"path":deck}))?;
    s.execute("export.html", &json!({"to":dir.join("template.html")}))?;
    Ok(())
}
