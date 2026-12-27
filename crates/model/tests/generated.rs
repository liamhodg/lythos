//! Deterministic, bounded mutations. Each failure identifies a replayable seed.
//! Run more cases with LYTHOS_PARSER_CASES on the scheduled runner.
#![allow(clippy::unwrap_used)]
use lythos_model::{DeckText, StageData, normalise_inline, strip_active};
use serde_json::json;

fn mutate(mut input: Vec<u8>, mut seed: usize) -> Vec<u8> {
    let alphabet = b"\0\n\t<>[]{}\":,\\1239+-e./!#@\x80\xff";
    for _ in 0..1 + (seed % 6) {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let at = (seed >> 8) % input.len().max(1);
        let byte = alphabet[seed % alphabet.len()];
        match seed % 5 {
            0 => input.truncate(at),
            1 if !input.is_empty() => input[at] = byte,
            2 if !input.is_empty() => {
                input.remove(at);
            }
            _ => input.insert(at, byte),
        }
    }
    input
}

#[test]
fn generated_models_preserve_unknown_fields_and_accepted_mutations_are_stable() {
    let cases = std::env::var("LYTHOS_PARSER_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(96usize).min(20_000);
    for seed in 0..cases {
        let text = ["é", "漢字", "α <b>β</b>", "\u{0}", "<span title='a>b'>λ</span>", "👩🏾‍🔬", "\\\"\n"][seed % 7];
        let unknown = json!({"tag":text,"neg":-(seed as i64),"nested":[null,seed,false,{"extension":text}]});
        let card = json!({"slides":[{"blocks":[{"title":text,"vendor":unknown}],"vendor":unknown}],"vendor":unknown});
        let stage = json!({"lythos":1,"shots":{"a":{"vendor":unknown,"cam":{"mode":"keys","keys":[{"t":0.5,"pos":[-1,0,2],"target":[0,1,0],"vendor":unknown}]}}},"vendor":unknown});
        let deck = DeckText::parse(&card.to_string()).unwrap();
        let scene = StageData::parse(&stage.to_string()).unwrap();
        let decoded = serde_json::to_value(&deck).unwrap();
        assert_eq!(decoded["slides"][0]["blocks"][0]["vendor"], unknown, "seed {seed}");
        assert_eq!(serde_json::to_value(&scene).unwrap()["shots"]["a"]["cam"]["keys"][0]["vendor"], unknown, "seed {seed}");
        for source in [card.to_string(), stage.to_string(), text.into()] {
            let bytes = mutate(source.into_bytes(), seed);
            let input = String::from_utf8_lossy(&bytes);
            // Exercise both the Unicode text routines and the JSON readers.
            let _ = normalise_inline(&input);
            let _ = strip_active(&input);
            if let Ok(text) = DeckText::parse(&input) {
                assert_eq!(DeckText::parse(&text.to_json().unwrap()).unwrap(), text, "seed {seed}");
            }
            if let Ok(stage) = StageData::parse(&input) {
                assert_eq!(StageData::parse(&stage.to_json().unwrap()).unwrap(), stage, "seed {seed}");
            }
        }
    }
}
