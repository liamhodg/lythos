use lythos_engine::{
    Rects, ShotInfo, Target,
    camera::Sphere,
    cmd::scene::{Authored, Sample},
};
use serde::Deserialize;
use serde_json::Value;

pub enum StageCommand<'a> {
    SetBlock { slide: usize, block: usize, data: &'a lythos_model::Block },
    SetCard { slide: usize, data: &'a lythos_model::Slide },
    SetStage { stage: Option<&'a lythos_model::StageData> },
    BeginEdit { id: u64, slide: usize, block: usize, kind: &'a str, point: Option<(i32, i32)> },
    EndEdit { id: u64 },
    Exec { cmd: &'a str, value: Option<&'a str> },
    EditCopy,
    EditCut,
    EditInsert { text: &'a str },
    EditSelectAll,
    EditTab { forward: bool },
    RenderTex { id: u64, tex: &'a str, display: bool, macros: &'a Value },
    InsertHtml { html: &'a str, back: usize },
    Goto { shot: usize, travel: bool, time: Option<f64> },
    Time(f64),
    Play { on: bool },
    Fullscreen { on: bool },
    DeckUi { controls: bool, progress: bool, click: bool, show: Option<bool> },
    Sample { id: u64, shot: usize, poster: f64 },
    Frame { id: u64, show: &'a [String] },
    ReadCamera { id: u64 },
    Preview { pos: [f64; 3], target: [f64; 3], fov: f64 },
    ClearPreview,
    LabelPick { id: u64, group: &'a str, x: f64, y: f64 },
    LabelOffset { id: &'a str, dx: f64, dy: f64 },
    Settle { id: u64, shot: usize, t: f64 },
}

impl StageCommand<'_> {
    pub fn wire(&self) -> Value {
        use serde_json::json;
        match *self {
            Self::SetBlock { slide, block, data } => {
                json!({"op":"block.set","slide":slide,"block":block,"data":data})
            }
            Self::SetCard { slide, data } => json!({"op":"card.set","slide":slide,"data":data}),
            Self::SetStage { stage } => json!({"op":"stage.set","stage":stage}),
            Self::BeginEdit { id, slide, block, kind, point } => {
                let mut msg = json!({"op":"edit.begin","editId":id,"slide":slide,"block":block,"kind":kind});
                if let Some((x, y)) = point {
                    msg["x"] = json!(x);
                    msg["y"] = json!(y);
                }
                msg
            }
            Self::EndEdit { id } => json!({"op":"edit.end","editId":id}),
            Self::Exec { cmd, value } => match value {
                Some(v) => json!({"op":"exec","cmd":cmd,"value":v}),
                None => json!({"op":"exec","cmd":cmd}),
            },
            Self::EditCopy => json!({"op":"edit.copy"}),
            Self::EditCut => json!({"op":"edit.cut"}),
            Self::EditInsert { text } => json!({"op":"edit.insert","text":text}),
            Self::EditSelectAll => json!({"op":"edit.selectAll"}),
            Self::EditTab { forward } => json!({"op":"edit.tab","forward":forward}),
            Self::RenderTex { id, tex, display, macros } => {
                json!({"op":"tex.render","id":id,"tex":tex,"display":display,"macros":macros})
            }
            Self::InsertHtml { html, back } => json!({"op":"edit.insertHtml","html":html,"back":back}),
            Self::Goto { shot, travel, time } => {
                let mut msg = json!({"op":"goto","shot":shot,"travel":travel});
                if let Some(t) = time {
                    msg["t"] = if t == 0.0 { json!(0) } else { json!(t) };
                }
                msg
            }
            Self::Time(t) => json!({"op":"time","t":t}),
            Self::Play { on } => json!({"op":"play","on":on}),
            Self::Fullscreen { on } => json!({"op":"fs.state","on":on}),
            Self::DeckUi { controls, progress, click, show } => {
                let mut msg = json!({"op":"deck.ui","controls":controls,"progress":progress,"click":click});
                if let Some(show) = show {
                    msg["show"] = json!(show);
                }
                msg
            }
            Self::Sample { id, shot, poster } => {
                json!({"op":"cam.sample","id":id,"shot":shot,"poster":poster,"ts":[0.0]})
            }
            Self::Frame { id, show } => json!({"op":"cam.frame","id":id,"show":show}),
            Self::ReadCamera { id } => json!({"op":"cam.get","id":id}),
            Self::Preview { pos, target, fov } => json!({"op":"cam.preview","pos":pos,"target":target,"fov":fov}),
            Self::ClearPreview => json!({"op":"cam.preview"}),
            Self::LabelPick { id, group, x, y } => json!({"op":"label.pick","id":id,"group":group,"x":x,"y":y}),
            Self::LabelOffset { id, dx, dy } => json!({"op":"label.offset","id":id,"dx":dx,"dy":dy}),
            Self::Settle { id, shot, t } => json!({"op":"settle","id":id,"shot":shot,"t":t}),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum PageMsg {
    Ready {
        shots: Vec<ShotInfo>,
        level: u8,
        groups: Vec<String>,
        labels: Vec<lythos_engine::LabelInfo>,
        fonts: Vec<String>,
    },
    Strings(Vec<String>),
    NoGl,
    CamSampled {
        id: u64,
        authored: Authored,
    },
    CamState {
        pos: [f64; 3],
        target: [f64; 3],
        fov: f64,
    },
    CamFramed {
        id: u64,
        spheres: Vec<Sphere>,
    },
    /// Where a click landed in a group's space (answer to `label.pick`); `None` if it missed.
    LabelPicked(Option<[f64; 3]>),
    Rects(Rects),
    Time {
        shot: usize,
        t: f64,
        phase: u8,
        travelling: bool,
    },
    Nav {
        shot: usize,
    },
    Settled {
        id: u64,
        texts: Vec<TextRun>,
    },
    Error(String),
    TextInput {
        slide: usize,
        block: usize,
        html: String,
    },
    /// The page retained a draft that exceeds the engine's byte limit.
    TextLimit {
        slide: usize,
        block: usize,
    },
    SelState(SelState),
    Clip {
        text: String,
        cut: bool,
    },
    EditCommit,
    /// Tab went past the last text of a box: move to the neighbouring block.
    EditNeighbour {
        forward: bool,
    },
    EditFail(String),
    /// The page finished ending an edit, after a last `text.input`.
    EditEnded,
    Fullscreen {
        on: bool,
    },
    TexResult(TexResult),
    /// `$source$` was just typed in the block being edited; `back` characters before the caret.
    EditDollar {
        tex: String,
        back: usize,
    },
    Other(String),
}

/// One run of text the page drew, in stage pixels.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TextRun {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TexResult {
    pub id: u64,
    /// KaTeX's HTML, or the message of the error.
    pub outcome: Result<String, String>,
    pub ms: f64,
    pub pos: Option<usize>,
    pub len: usize,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ReadyBody {
    fonts: Vec<String>,
    shots: Vec<ShotInfo>,
    level: u8,
    groups: Vec<Option<String>>,
    labels: Vec<lythos_engine::LabelInfo>,
}

fn vec3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
}

pub fn parse(v: &Value) -> Option<PageMsg> {
    let op = v.get("op")?.as_str()?;
    let n = |k: &str| v.get(k).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
    let f = |k: &str| v.get(k).and_then(Value::as_f64);
    let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    Some(match op {
        "ready" => {
            let body = ReadyBody::deserialize(v).ok()?;
            PageMsg::Ready {
                shots: body.shots,
                level: body.level,
                groups: body.groups.into_iter().flatten().collect(),
                labels: body.labels,
                fonts: body.fonts,
            }
        }
        "nogl" => PageMsg::NoGl,
        "strings" => PageMsg::Strings(
            v.get("list")?.as_array()?.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
        ),
        "rects" => PageMsg::Rects(Rects::deserialize(v).ok()?),
        "time" => PageMsg::Time {
            shot: n("shot")?,
            t: f("t").unwrap_or(0.0),
            phase: v.get("phase").and_then(Value::as_u64).and_then(|p| u8::try_from(p).ok()).unwrap_or(2),
            travelling: b("travelling"),
        },
        "nav" => PageMsg::Nav { shot: n("shot")? },
        "settled" => PageMsg::Settled {
            id: v.get("id").and_then(Value::as_u64)?,
            texts: v
                .get("texts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|t| TextRun::deserialize(t).ok())
                .collect(),
        },
        "text.limit" => PageMsg::TextLimit { slide: n("slide")?, block: n("block")? },
        "text.input" => {
            let html = v.get("html").and_then(Value::as_str)?;
            PageMsg::TextInput { slide: n("slide")?, block: n("block")?, html: html.to_owned() }
        }
        "sel.state" => PageMsg::SelState(SelState {
            bold: b("bold"),
            italic: b("italic"),
            underline: b("underline"),
            strike: b("strike"),
            sub: b("sub"),
            sup: b("sup"),
            maths: b("maths"),
            bullets: b("bullets"),
            numbering: b("numbering"),
            collapsed: v.get("collapsed").and_then(Value::as_bool).unwrap_or(true),
        }),
        "clip" => {
            PageMsg::Clip { text: v.get("text").and_then(Value::as_str).unwrap_or("").to_owned(), cut: b("cut") }
        }
        "cam.sampled" if b("ok") => {
            let samples = v
                .get("samples")?
                .as_array()?
                .iter()
                .map(|c| {
                    Some(Sample {
                        t: c.get("t")?.as_f64()?,
                        pos: vec3(c.get("pos")?)?,
                        target: vec3(c.get("target")?)?,
                    })
                })
                .collect::<Option<_>>()?;
            PageMsg::CamSampled {
                id: v.get("id")?.as_u64()?,
                authored: Authored {
                    samples,
                    settle: Some(f("settle").unwrap_or(2.5)),
                    drift: Some(v.get("drift").and_then(vec3).unwrap_or_default()),
                },
            }
        }
        "cam.state" => PageMsg::CamState {
            pos: vec3(v.get("pos")?)?,
            target: vec3(v.get("target")?)?,
            fov: f("fov").unwrap_or(lythos_engine::camera::DEFAULT_FOV),
        },
        "cam.framed" => PageMsg::CamFramed {
            id: v.get("id")?.as_u64()?,
            spheres: v
                .get("spheres")?
                .as_array()?
                .iter()
                .map(|s| Some(Sphere { c: vec3(s.get("c")?)?, r: s.get("r")?.as_f64()? }))
                .collect::<Option<_>>()?,
        },
        "label.picked" => PageMsg::LabelPicked(if b("ok") { v.get("local").and_then(vec3) } else { None }),
        "fullscreen" => PageMsg::Fullscreen { on: b("on") },
        "tex.result" => {
            let ok = b("ok");
            let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
            PageMsg::TexResult(TexResult {
                id: v.get("id").and_then(Value::as_u64)?,
                outcome: if ok { Ok(text("html")) } else { Err(text("error")) },
                ms: f("ms").unwrap_or(0.0),
                pos: n("pos"),
                len: n("len").unwrap_or(0),
            })
        }
        "edit.dollar" => {
            PageMsg::EditDollar { tex: v.get("tex").and_then(Value::as_str)?.to_owned(), back: n("back")? }
        }
        "edit.commit" => PageMsg::EditCommit,
        "edit.fail" => PageMsg::EditFail(
            v.get("reason").and_then(Value::as_str).unwrap_or("editing could not start").to_owned(),
        ),
        "edit.ended" => PageMsg::EditEnded,
        "edit.neighbour" => {
            PageMsg::EditNeighbour { forward: v.get("forward").and_then(Value::as_bool).unwrap_or(true) }
        }
        "error" => PageMsg::Error(format!(
            "{} ({}:{})",
            v.get("message").and_then(Value::as_str).unwrap_or("script error"),
            v.get("source").and_then(Value::as_str).unwrap_or(""),
            v.get("line").and_then(Value::as_u64).unwrap_or(0)
        )),
        other => PageMsg::Other(other.to_owned()),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelState {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub sub: bool,
    pub sup: bool,
    pub maths: bool,
    pub bullets: bool,
    pub numbering: bool,
    pub collapsed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Control(String),
    Element(Target),
    Scene,
}

/// How wide the band around a card is that selects the card, in stage pixels.
pub const CARD_EDGE: f64 = 8.0;

/// Topmost first: the deck's controls, then card blocks (later blocks are drawn above earlier
/// ones), then 3D labels, then the inset. Text in a box would resolve to its deepest child; the
/// page reports block-level rectangles, so a block is the finest target here.
pub fn hit_test(r: &Rects, x: f64, y: f64) -> Hit {
    if let Some(c) = r.ctl.iter().find(|c| c.rect.contains(x, y)) {
        return Hit::Control(c.id.clone());
    }
    if let Some((slide, blocks)) = r.card_blocks()
        && let Some(b) = blocks.iter().rev().find(|b| b.rect.contains(x, y))
    {
        return Hit::Element(Target::Block { slide, block: b.index });
    }
    if let Some(card) = &r.card {
        let c = card.rect;
        let outer = lythos_engine::Rect {
            x: c.x - CARD_EDGE,
            y: c.y - CARD_EDGE,
            w: c.w + 2.0 * CARD_EDGE,
            h: c.h + 2.0 * CARD_EDGE,
        };
        let inner = lythos_engine::Rect {
            x: c.x + CARD_EDGE,
            y: c.y + CARD_EDGE,
            w: (c.w - 2.0 * CARD_EDGE).max(0.0),
            h: (c.h - 2.0 * CARD_EDGE).max(0.0),
        };
        if outer.contains(x, y) && !inner.contains(x, y) {
            return Hit::Element(Target::Card { slide: card.slide });
        }
    }
    if let Some(l) = r.labels.iter().rev().find(|l| l.rect.contains(x, y)) {
        return Hit::Element(Target::Label { id: if l.id.is_empty() { l.text.clone() } else { l.id.clone() } });
    }
    if r.inset.is_some_and(|i| i.contains(x, y)) {
        return Hit::Element(Target::Inset);
    }
    Hit::Scene
}

pub fn rect_of(r: &Rects, t: &Target) -> Option<lythos_engine::Rect> {
    match t {
        Target::Block { slide, block } => r.block(*slide, *block).map(|b| b.rect),
        Target::Card { slide } => r.card.as_ref().filter(|c| c.slide == *slide).map(|c| c.rect),
        Target::Label { id } => {
            r.labels.iter().find(|l| &l.id == id || (l.id.is_empty() && &l.text == id)).map(|l| l.rect)
        }
        Target::Inset => r.inset,
        Target::Scene => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lythos_engine::{BlockRect, CardRect, CtlRect, LabelRect, Rect};
    use serde_json::json;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    fn rects() -> Rects {
        let mut rects = Rects::for_card(
            6,
            CardRect { slide: 6, rect: r(56.0, 63.0, 672.0, 600.0) },
            vec![
                BlockRect { index: 0, rect: r(90.0, 90.0, 100.0, 30.0), font_px: None, look: Default::default() },
                BlockRect {
                    index: 1,
                    rect: r(90.0, 150.0, 572.0, 97.0),
                    font_px: Some(52.0),
                    look: Default::default(),
                },
                BlockRect { index: 2, rect: r(90.0, 200.0, 572.0, 97.0), font_px: None, look: Default::default() },
            ],
        );
        rects.labels = vec![LabelRect {
            id: String::new(),
            ax: None,
            ay: None,
            text: "support".into(),
            rect: r(800.0, 300.0, 80.0, 30.0),
        }];
        rects.inset = Some(r(1100.0, 560.0, 453.0, 297.0));
        rects.ctl = vec![CtlRect { id: "bnext".into(), rect: r(1480.0, 18.0, 42.0, 42.0) }];
        rects
    }

    #[test]
    fn hits_resolve_topmost_first() {
        let rs = rects();
        assert_eq!(hit_test(&rs, 1500.0, 30.0), Hit::Control("bnext".into()));
        assert_eq!(hit_test(&rs, 100.0, 100.0), Hit::Element(Target::Block { slide: 6, block: 0 }));
        assert_eq!(
            hit_test(&rs, 100.0, 220.0),
            Hit::Element(Target::Block { slide: 6, block: 2 }),
            "the later block is above the earlier one"
        );
        assert_eq!(hit_test(&rs, 820.0, 310.0), Hit::Element(Target::Label { id: "support".into() }));
        assert_eq!(hit_test(&rs, 1200.0, 700.0), Hit::Element(Target::Inset));
        assert_eq!(hit_test(&rs, 5.0, 5.0), Hit::Scene);
    }

    #[test]
    fn the_cards_edge_selects_the_card_but_a_block_inside_the_band_wins() {
        let rs = rects();
        assert_eq!(hit_test(&rs, 56.0, 300.0), Hit::Element(Target::Card { slide: 6 }), "on the left edge");
        assert_eq!(hit_test(&rs, 726.0, 300.0), Hit::Element(Target::Card { slide: 6 }), "on the right edge");
        assert_eq!(hit_test(&rs, 48.5, 300.0), Hit::Element(Target::Card { slide: 6 }), "just outside the edge");
        assert_eq!(hit_test(&rs, 40.0, 300.0), Hit::Scene);
        assert_eq!(hit_test(&rs, 300.0, 400.0), Hit::Scene, "the card's middle is empty stage");
    }

    #[test]
    fn selected_rects_are_found_only_while_their_card_is_on_show() {
        let rs = rects();
        assert_eq!(rect_of(&rs, &Target::Block { slide: 6, block: 1 }), Some(r(90.0, 150.0, 572.0, 97.0)));
        assert_eq!(rect_of(&rs, &Target::Block { slide: 5, block: 1 }), None);
        assert_eq!(rect_of(&rs, &Target::Block { slide: 6, block: 9 }), None);
        assert_eq!(rect_of(&rs, &Target::Scene), None);
    }

    #[test]
    fn camera_samples_require_a_time_but_default_to_no_drift() {
        let mut reply = json!({"op":"cam.sampled","id":7,"ok":true,
            "samples":[{"pos":[1,2,3],"target":[4,5,6]}]});
        assert_eq!(parse(&reply), None);
        reply["samples"][0]["t"] = json!(0.5);
        let Some(PageMsg::CamSampled { id, authored }) = parse(&reply) else { panic!("missing sample") };
        assert_eq!((id, authored.settle, authored.drift), (7, Some(2.5), Some([0.0; 3])));
        assert_eq!(authored.samples, [Sample { t: 0.5, pos: [1., 2., 3.], target: [4., 5., 6.] }]);
    }

    #[test]
    fn camera_and_settle_wire_messages_preserve_request_identity() {
        let ask = StageCommand::Frame { id: 7, show: &["studio".into()] }.wire();
        assert_eq!(ask, json!({"op":"cam.frame","id":7,"show":["studio"]}));
        let reply = json!({"op":"cam.framed","id":ask["id"],"spheres":[{"c":[1,2,3],"r":1}]});
        assert_eq!(
            parse(&reply),
            Some(PageMsg::CamFramed { id: 7, spheres: vec![Sphere { c: [1., 2., 3.], r: 1. }] })
        );
        assert_eq!(parse(&json!({"op":"cam.framed","spheres":[]})), None);
        let settle = StageCommand::Settle { id: 8, shot: 3, t: 2.5 }.wire();
        assert_eq!(settle, json!({"op":"settle","id":8,"shot":3,"t":2.5}));
        assert_eq!(
            parse(&json!({"op":"settled","id":settle["id"]})),
            Some(PageMsg::Settled { id: 8, texts: vec![] })
        );
    }

    #[test]
    fn editing_and_typesetting_messages_preserve_origin_and_optional_coordinates() {
        let begin =
            StageCommand::BeginEdit { id: 9, slide: 4, block: 1, kind: "title", point: Some((10, 20)) }.wire();
        assert_eq!(begin, json!({"op":"edit.begin","editId":9,"slide":4,"block":1,"kind":"title","x":10,"y":20}));
        assert_eq!(StageCommand::EndEdit { id: 9 }.wire(), json!({"op":"edit.end","editId":9}));
        let request = StageCommand::RenderTex { id: 7, tex: "x", display: false, macros: &json!({}) }.wire();
        assert_eq!(request, json!({"op":"tex.render","id":7,"tex":"x","display":false,"macros":{}}));
        assert!(matches!(
            parse(&json!({"op":"tex.result","id":request["id"],"ok":true,"html":"x","ms":1})),
            Some(PageMsg::TexResult(TexResult { id: 7, outcome: Ok(_), .. }))
        ));
        assert_eq!(
            StageCommand::Goto { shot: 3, travel: false, time: None }.wire(),
            json!({"op":"goto","shot":3,"travel":false})
        );
        assert_eq!(
            StageCommand::Goto { shot: 1, travel: true, time: Some(0.) }.wire(),
            json!({"op":"goto","shot":1,"travel":true,"t":0})
        );
        assert_eq!(StageCommand::Exec { cmd: "bold", value: None }.wire(), json!({"op":"exec","cmd":"bold"}));
        assert_eq!(
            StageCommand::Exec { cmd: "colour", value: Some("#fff") }.wire(),
            json!({"op":"exec","cmd":"colour","value":"#fff"})
        );
        assert_eq!(StageCommand::EditSelectAll.wire(), json!({"op":"edit.selectAll"}));
        assert_eq!(StageCommand::EditTab { forward: false }.wire(), json!({"op":"edit.tab","forward":false}));
        assert_eq!(StageCommand::Play { on: true }.wire(), json!({"op":"play","on":true}));
        assert_eq!(StageCommand::Fullscreen { on: true }.wire(), json!({"op":"fs.state","on":true}));
        assert_eq!(
            StageCommand::DeckUi { controls: true, progress: false, click: true, show: None }.wire(),
            json!({"op":"deck.ui","controls":true,"progress":false,"click":true})
        );
        assert_eq!(
            StageCommand::DeckUi { controls: true, progress: true, click: false, show: Some(true) }.wire(),
            json!({"op":"deck.ui","controls":true,"progress":true,"click":false,"show":true})
        );
        assert_eq!(
            StageCommand::LabelPick { id: 3, group: "g", x: 10.0, y: 20.0 }.wire(),
            json!({"op":"label.pick","id":3,"group":"g","x":10.0,"y":20.0})
        );
        assert_eq!(
            StageCommand::LabelOffset { id: "a", dx: 1.5, dy: -2.0 }.wire(),
            json!({"op":"label.offset","id":"a","dx":1.5,"dy":-2.0})
        );
    }

    #[test]
    fn editing_messages_parse() {
        assert_eq!(
            parse(&json!({"op":"text.input","slide":6,"block":1,"html":"a<i>b</i>"})),
            Some(PageMsg::TextInput { slide: 6, block: 1, html: "a<i>b</i>".into() })
        );
        assert_eq!(parse(&json!({"op":"text.input","slide":6,"block":1})), None, "html is required");
        match parse(&json!({"op":"sel.state","bold":true,"italic":false,"collapsed":false})) {
            Some(PageMsg::SelState(s)) => assert_eq!((s.bold, s.italic, s.collapsed), (true, false, false)),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            parse(&json!({"op":"clip","text":"hi","cut":true})),
            Some(PageMsg::Clip { text: "hi".into(), cut: true })
        );
        assert_eq!(parse(&json!({"op":"edit.commit"})), Some(PageMsg::EditCommit));
        assert_eq!(parse(&json!({"op":"edit.ended"})), Some(PageMsg::EditEnded));
        assert!(
            matches!(parse(&json!({"op":"edit.fail","reason":"gone"})), Some(PageMsg::EditFail(r)) if r == "gone")
        );
    }

    #[test]
    fn page_messages_parse_and_bad_ones_are_dropped() {
        let ready = json!({"op":"ready","page":1,"level":2,"shots":[{"key":"a","same":false,"card":0,"poster":7}],"groups":["m0",null]});
        match parse(&ready) {
            Some(PageMsg::Ready { shots, level, groups, .. }) => {
                assert_eq!((shots.len(), level, groups), (1, 2, vec!["m0".to_string()]));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(parse(&json!({"op":"nav","shot":3})), Some(PageMsg::Nav { shot: 3 }));
        assert_eq!(parse(&json!({"op":"settled","id":9})), Some(PageMsg::Settled { id: 9, texts: vec![] }));
        assert!(matches!(
            parse(&json!({"op":"time","shot":1,"t":1.5,"phase":2,"travelling":true})),
            Some(PageMsg::Time { travelling: true, .. })
        ));
        assert_eq!(parse(&json!({"op":"nav"})), None, "a nav without a shot is dropped");
        assert_eq!(parse(&json!({"nope":1})), None);
        assert!(
            matches!(parse(&json!({"op":"error","message":"boom","source":"app.js","line":4})), Some(PageMsg::Error(m)) if m.contains("boom"))
        );
        assert!(matches!(parse(&json!({"op":"mystery"})), Some(PageMsg::Other(_))));
    }
}
