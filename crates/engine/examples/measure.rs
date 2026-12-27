//! Local, non-gating reference-deck timing samples. No desktop runtime needed.
//! Run with cargo run --locked --release -p lythos-engine --example measure
//! Use the same public commands as the initial version so the harness can
//! be copied into older checkouts without changing the workload.
use lythos_engine::Session;
use lythos_model::DeckText;
use serde_json::json;
use std::{hint::black_box, path::PathBuf, time::Instant};

fn measure<T, E>(op: impl FnOnce() -> Result<T, E>) -> Result<f64, E> {
    let start = Instant::now();
    let result = black_box(op()?);
    let ms = start.elapsed().as_secs_f64() * 1e3;
    drop(result);
    Ok(ms)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/free-decompression-v3.lys");
    let dir = tempfile::tempdir()?;
    let output = dir.path().join("timing.lys");
    let mut s = Session::new();
    let open = json!({"path":fixture});
    s.execute("file.open", &open)?;
    let model = s.doc()?.text.as_ref().ok_or("missing text")?.clone();
    let source = model.to_json()?;
    // Establish the runtime and destination outside the repeat measurements.
    s.execute("file.save_as", &json!({"path":output}))?;
    let mut samples = std::collections::BTreeMap::new();
    for trial in 0..55 {
        let mut record = |name: &'static str, ms: f64| {
            if trial >= 5 {
                samples.entry(name).or_insert_with(Vec::new).push(ms);
            }
        };
        let mut separate = Session::new();
        record("open", measure(|| separate.execute("file.open", &open))?);
        record("parse_text", measure(|| DeckText::parse(black_box(&source)))?);
        record("serialize_text", measure(|| black_box(&model).to_json())?);
        let edit = json!({"target":{"slide":6,"block":1},"html":format!("Sample {trial}")});
        record("edit", measure(|| s.execute("block.text", &edit))?);
        record("undo", measure(|| s.undo())?);
        record("redo", measure(|| s.redo())?);
        let equation = json!({"target":{"slide":6,"block":2},"tex":format!("x={trial}"),"html":format!("<span>x={trial}</span>")});
        record("equation", measure(|| s.execute("block.tex", &equation))?);
        record("save", measure(|| s.execute("file.save", &json!({})))?);
    }
    let mut report = serde_json::Map::new();
    for (name, mut times) in samples {
        let raw = times.clone();
        times.sort_by(f64::total_cmp);
        let n = times.len();
        report.insert(
            name.into(),
            json!({"samples":n,"median_ms":(times[n/2-1]+times[n/2])/2.0,
            "p95_ms":times[(95*n).div_ceil(100)-1],"max_ms":times[n-1],"raw_ms":raw}),
        );
    }
    let mut check = Session::new();
    check.execute("file.open", &json!({"path":output}))?;
    assert_eq!(check.doc()?.text, s.doc()?.text);
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
