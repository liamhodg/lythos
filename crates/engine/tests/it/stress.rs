use super::{fixture, opened};
use lythos_archive::Archive;
use lythos_engine::Session;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

#[test]
fn damaged_archives_never_panic_and_parse_quickly() {
    let bytes = std::fs::read(fixture()).unwrap();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let worst = std::cell::Cell::new(Duration::ZERO);
    let try_one = |b: &[u8], what: &str| {
        let t = Instant::now();
        let _ = Archive::from_bytes(b);
        let d = t.elapsed();
        if d > worst.get() {
            worst.set(d);
        }
        assert!(d < Duration::from_secs(3), "{what} took {d:?}");
    };
    for i in 0..200 {
        let cut = rng.below(bytes.len());
        try_one(&bytes[..cut], &format!("truncation {i} at {cut}"));
    }
    for i in 0..300 {
        let mut b = bytes.clone();
        for _ in 0..1 + rng.below(8) {
            let at = if rng.below(2) == 0 {
                rng.below(b.len() / 512) * 512 + rng.below(512)
            } else {
                rng.below(b.len())
            };
            let at = at.min(b.len() - 1);
            b[at] = rng.next() as u8;
        }
        try_one(&b, &format!("flip {i}"));
    }
    let mut b = bytes.clone();
    b[124..135].copy_from_slice(b"77777777777");
    try_one(&b, "huge size field");
    try_one(&vec![0xFF; 4096], "0xFF");
    try_one(&[], "empty");
    try_one(&[0u8; 100_000], "zeros");
    println!("[stress] slowest archive parse {:?}", worst.get());
}

fn params_zoo() -> Vec<Value> {
    let big = "x".repeat(200_000);
    vec![
        Value::Null,
        json!({}),
        json!([]),
        json!("text"),
        json!(-1),
        json!({ "shot": -1 }),
        json!({ "shot": u64::MAX }),
        json!({ "shot": 1e300 }),
        json!({ "shot": "a" }),
        json!({ "slide": u64::MAX, "block": u64::MAX }),
        json!({ "target": { "slide": 9999, "block": 9999 } }),
        json!({ "target": { "slide": -1, "block": 0 } }),
        json!({ "target": null, "text": null }),
        json!({ "key": "", "text": "", "value": "" }),
        json!({ "key": "no-such-shot", "name": "no-such", "member": "../../etc/passwd" }),
        json!({ "html": big, "text": big, "value": big, "tex": big }),
        json!({ "px": f64::MAX, "value": f64::MIN, "rate": -5.0, "fov": 0.0 }),
        json!({ "set": { "rate": 1e308, "tOff": -1e308, "tMax": null }, "unset": ["nonsense", ""] }),
        json!({ "ops": [{}], "op": "orbit", "dx": 1e308, "dy": f64::NAN.to_string() }),
        json!({ "text": "\u{0}\u{202e}\u{1F600}<script>alert(1)</script>", "html": "<<<>>>&&&" }),
        json!({ "base64": "!!!notbase64", "member": "a.js" }),
        json!({ "path": "/definitely/not/here.lys" }),
    ]
}

#[test]
fn hostile_parameters_never_panic_or_hang() {
    let mut s = opened();
    let ids: Vec<String> = s.commands().into_iter().map(|c| c.id.to_owned()).collect();
    let skip = |id: &str| {
        matches!(id, "file.open" | "file.new" | "file.save" | "file.save_as" | "file.close" | "export.html")
    };
    let mut slow: Vec<(String, Duration)> = Vec::new();
    let mut calls = 0;
    for id in &ids {
        if skip(id) || id.starts_with("export.") || id.starts_with("file.") {
            continue;
        }
        for p in params_zoo() {
            let t = Instant::now();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = s.execute(id, &p);
            }));
            assert!(r.is_ok(), "{id} panicked on {}", p.to_string().chars().take(120).collect::<String>());
            let d = t.elapsed();
            calls += 1;
            if d > Duration::from_millis(400) {
                slow.push((format!("{id} {}", p.to_string().chars().take(60).collect::<String>()), d));
            }
        }
        assert!(s.execute("inspect.deck", &json!({})).is_ok(), "{id} left the deck unreadable");
    }
    println!("[stress] {calls} hostile calls");
    assert!(slow.is_empty(), "slow commands: {slow:?}");
}

#[test]
fn random_command_sequences_with_undo_keep_the_deck_savable() {
    let mut s = opened();
    let ids: Vec<String> = s
        .commands()
        .into_iter()
        .map(|c| c.id.to_owned())
        .filter(|id| !id.starts_with("file.") && !id.starts_with("export.") && !id.starts_with("edit."))
        .collect();
    let zoo = params_zoo();
    let mut rng = Rng(42);
    let t = Instant::now();
    for step in 0..600 {
        let id = &ids[rng.below(ids.len())];
        let p = &zoo[rng.below(zoo.len())];
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = s.execute(id, p);
            if rng.below(5) == 0 {
                let _ = s.execute("edit.undo", &json!({}));
            }
            if rng.below(9) == 0 {
                let _ = s.execute("edit.redo", &json!({}));
            }
        }));
        assert!(r.is_ok(), "step {step}: {id} {p}");
    }
    assert!(t.elapsed() < Duration::from_secs(30), "600 random steps took {:?}", t.elapsed());
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("fuzzed.lys");
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    let mut s2 = Session::new();
    s2.execute("file.open", &json!({ "path": out })).unwrap();
    assert!(s2.execute("inspect.deck", &json!({})).is_ok());
}

#[test]
fn everyday_editing_steps_are_each_quick() {
    let mut s = opened();
    let mut worst: Vec<(String, Duration)> = Vec::new();
    let mut time = |s: &mut Session, label: &str, id: &str, p: Value| {
        let t = Instant::now();
        let r = s.execute(id, &p);
        let d = t.elapsed();
        worst.push((format!("{label}: {id} {}", if r.is_ok() { "ok" } else { "refused" }), d));
    };
    for i in 0..60 {
        time(
            &mut s,
            "type",
            "block.text",
            json!({ "target": { "slide": 6, "block": 1 }, "html": format!("Typing along, letter {i}") }),
        );
    }
    for i in 0..30 {
        time(&mut s, "size", "format.size", json!({ "target": { "slide": 6, "block": 1 }, "px": 20 + i }));
        time(
            &mut s,
            "colour",
            "format.colour",
            json!({ "target": { "slide": 6, "block": 1 }, "value": format!("#{:06x}", i * 5000) }),
        );
        time(&mut s, "bold", "format.bold", json!({ "target": { "slide": 6, "block": 1 } }));
    }
    for i in 0..40 {
        time(
            &mut s,
            "camera",
            "camera.edit",
            json!({ "op": "orbit", "dx": 0.01 * f64::from(i), "dy": 0.0, "shot": "title" }),
        );
        time(&mut s, "rate", "shot.set", json!({ "set": { "rate": 1.0 + f64::from(i) / 40.0 } }));
    }
    for _ in 0..15 {
        time(&mut s, "hide", "shot.hide", json!({ "key": "wall" }));
        time(&mut s, "duplicate", "shot.duplicate", json!({ "key": "imnet" }));
        time(&mut s, "undo", "edit.undo", json!({}));
        time(&mut s, "undo", "edit.undo", json!({}));
        time(&mut s, "redo", "edit.redo", json!({}));
    }
    worst.sort_by_key(|(_, d)| std::cmp::Reverse(*d));
    for (l, d) in worst.iter().take(8) {
        println!("[stress] {d:>10.2?}  {l}");
    }
    // Debug builds run several times slower; the budget is for release.
    let budget = Duration::from_millis(if cfg!(debug_assertions) { 400 } else { 40 });
    let slow: Vec<_> = worst.iter().filter(|(_, d)| *d > budget).collect();
    assert!(slow.is_empty(), "steps a user would feel: {slow:?}");
}

fn copy_fixture(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let to = dir.join(name);
    std::fs::copy(fixture(), &to).unwrap();
    to
}

fn leftovers(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".saving"))
        .collect()
}

#[test]
fn many_save_edit_reopen_cycles_stay_the_same_size_and_leave_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_fixture(dir.path(), "cycle.lys");
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": path })).unwrap();
    let first = {
        s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Cycle 0" })).unwrap();
        s.execute("file.save", &json!({})).unwrap();
        std::fs::metadata(&path).unwrap().len()
    };
    let t = Instant::now();
    for i in 1..=25 {
        s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": format!("Cycle {i}") }))
            .unwrap();
        s.execute("file.save", &json!({})).unwrap();
        if i % 5 == 0 {
            let mut r = Session::new();
            r.execute("file.open", &json!({ "path": path })).unwrap();
            let title = r.doc().unwrap().text().unwrap().slides[6].blocks[1].title.clone().unwrap_or_default();
            assert_eq!(title, format!("Cycle {i}"));
        }
    }
    let last = std::fs::metadata(&path).unwrap().len();
    assert!(last.abs_diff(first) < 4096, "the file grew from {first} to {last} over 25 saves");
    assert!(leftovers(dir.path()).is_empty(), "temporary files left behind: {:?}", leftovers(dir.path()));
    assert!(t.elapsed() < Duration::from_secs(20), "25 saves took {:?}", t.elapsed());
}

#[test]
fn saves_that_cannot_work_fail_cleanly_and_keep_the_deck_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_fixture(dir.path(), "a.lys");
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": path })).unwrap();
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Unsaved edit" })).unwrap();
    let long = "n".repeat(300);
    for bad in [
        dir.path().join("no-such-dir/x.lys").to_string_lossy().into_owned(),
        dir.path().join(format!("{long}.lys")).to_string_lossy().into_owned(),
        dir.path().to_string_lossy().into_owned() + ".lys/",
        "/".to_owned(),
        "".to_owned(),
        "x.txt".to_owned(),
    ] {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            s.execute("file.save_as", &json!({ "path": bad }))
        }));
        assert!(r.is_ok(), "save_as {bad:?} panicked");
        assert!(r.unwrap().is_err(), "save_as {bad:?} should have been refused");
        let d = s.execute("inspect.deck", &json!({})).unwrap();
        assert_eq!(d["unsaved"], true, "a refused save must leave the deck unsaved ({bad:?})");
    }
    assert!(leftovers(dir.path()).is_empty());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro = dir.path().join("ro");
        std::fs::create_dir(&ro).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = s.execute("file.save_as", &json!({ "path": ro.join("x.lys") }));
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(r.is_err());
        assert_eq!(s.execute("inspect.deck", &json!({})).unwrap()["unsaved"], true);
    }
    for name in ["my talk (final) v2.lys", "Zürich – 講演.lys", "a.b.c.lys", "UPPER.LYS"] {
        let to = dir.path().join(name);
        s.execute("file.save_as", &json!({ "path": to })).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut r = Session::new();
        r.execute("file.open", &json!({ "path": to })).unwrap();
    }
}

#[test]
fn saving_over_a_file_someone_else_changed_is_not_silent() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_fixture(dir.path(), "shared.lys");
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": path })).unwrap();
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Mine" })).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let mut other = Session::new();
    other.execute("file.open", &json!({ "path": path })).unwrap();
    other.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Theirs" })).unwrap();
    other.execute("file.save", &json!({})).unwrap();
    let r = s.execute("file.save", &json!({}));
    assert!(r.is_err(), "the save overwrote someone else's change without saying so");
    s.execute("file.save", &json!({ "overwrite": true })).unwrap();
    let mut check = Session::new();
    check.execute("file.open", &json!({ "path": path })).unwrap();
    assert_eq!(check.doc().unwrap().text().unwrap().slides[6].blocks[1].title.clone().unwrap_or_default(), "Mine");
}

fn state_of(s: &Session) -> String {
    let d = s.doc().unwrap();
    format!("{}\n{}", serde_json::to_string(&d.text()).unwrap(), serde_json::to_string(&d.stage()).unwrap())
}

#[test]
fn block_editing_always_undoes_and_redoes_exactly() {
    let mut s = opened();
    let mut rng = Rng(7);
    let mut failures: Vec<String> = Vec::new();
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for step in 0..400 {
        let (slides, blocks_of): (usize, Vec<usize>) = {
            let t = s.doc().unwrap().text().unwrap();
            (t.slides.len(), t.slides.iter().map(|sl| sl.blocks.len()).collect())
        };
        let slide = rng.below(slides);
        let nb = blocks_of[slide].max(1);
        let block = rng.below(nb);
        let target = json!({ "slide": slide, "block": block });
        let f = |r: &mut Rng, lo: f64, hi: f64| lo + (hi - lo) * (r.below(10_000) as f64 / 10_000.0);
        let align_word = ["left", "center", "right"][rng.below(3)];
        let kind_word = ["tag", "title", "text"][rng.below(3)];
        let (name, id, params): (&str, &str, Value) = match rng.below(18) {
            0 => ("align", "format.align", json!({ "target": target, "value": align_word })),
            1 => ("bold", "format.bold", json!({ "target": target })),
            2 => ("italic", "format.italic", json!({ "target": target })),
            3 => ("size", "format.size", json!({ "target": target, "px": f(&mut rng, 6.0, 200.0) })),
            4 => ("grow", "format.grow", json!({ "target": target })),
            5 => (
                "colour",
                "format.colour",
                json!({ "target": target, "value": format!("#{:06x}", rng.below(0xFFFFFF)) }),
            ),
            6 => ("font", "format.font", json!({ "target": target, "family": "Georgia, serif" })),
            7 => {
                ("line height", "format.line_height", json!({ "target": target, "value": f(&mut rng, 0.8, 3.0) }))
            }
            8 => (
                "type",
                "block.text",
                json!({ "target": target, "html": format!("Typed <b>{}</b> & more", rng.below(1000)) }),
            ),
            9 => (
                "place",
                "block.place",
                json!({ "target": target, "box": { "x": f(&mut rng, -10.0, 100.0), "y": f(&mut rng, -10.0, 100.0), "w": f(&mut rng, 5.0, 90.0) } }),
            ),
            10 => (
                "free",
                "block.box",
                json!({ "target": target, "box": { "x": f(&mut rng, 0.0, 80.0), "y": f(&mut rng, 0.0, 80.0), "w": f(&mut rng, 10.0, 60.0) } }),
            ),
            11 => ("unplace", "block.box", json!({ "target": target, "box": null })),
            12 => ("move in card", "block.move", json!({ "target": target, "to": rng.below(nb) })),
            13 => (
                "insert text",
                "insert.text",
                json!({ "slide": slide, "kind": kind_word, "free": rng.below(2) == 0 }),
            ),
            14 => ("delete", "block.delete", json!({ "targets": [target] })),
            15 => ("hide", "block.hidden", json!({ "target": target, "value": rng.below(2) == 0 })),
            16 => (
                "card move",
                "card.box",
                json!({ "slide": slide, "box": { "x": f(&mut rng, 0.0, 60.0), "y": f(&mut rng, 0.0, 60.0), "w": f(&mut rng, 20.0, 80.0) } }),
            ),
            _ => ("clear", "format.clear", json!({ "target": target })),
        };
        let before = state_of(&s);
        let r = s.execute(id, &params);
        if r.is_err() {
            if state_of(&s) != before {
                failures.push(format!("step {step}: {name} was refused but changed the deck"));
            }
            continue;
        }
        *counts.entry(name).or_default() += 1;
        let after = state_of(&s);
        if after == before {
            continue;
        }
        let json_text = serde_json::to_string(&s.doc().unwrap().text()).unwrap();
        if lythos_model::DeckText::parse(&json_text).is_err() {
            failures.push(format!("step {step}: {name} left text.json unreadable"));
        }
        if s.execute("edit.undo", &json!({})).is_err() || state_of(&s) != before {
            failures.push(format!("step {step}: undo of {name} {params} did not restore the deck"));
            let _ = s.execute("edit.redo", &json!({}));
            continue;
        }
        if s.execute("edit.redo", &json!({})).is_err() || state_of(&s) != after {
            failures.push(format!("step {step}: redo of {name} did not reproduce the change"));
        }
    }
    println!("[stress] {counts:?}");
    assert!(
        failures.is_empty(),
        "{} problems:\n{}",
        failures.len(),
        failures.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn nonsense_geometry_and_sizes_are_kept_inside_what_can_be_shown() {
    let mut s = opened();
    let tgt = json!({ "slide": 6, "block": 1 });
    let probe = |s: &mut Session, id: &str, p: Value| -> String {
        let r = s.execute(id, &p);
        let b = &s.doc().unwrap().text().unwrap().slides[6].blocks[1];
        format!(
            "{id} {p} -> {} | box {:?} style {:?}",
            match &r {
                Ok(_) => "ok".to_owned(),
                Err(e) => format!("refused: {e}"),
            },
            b.box_,
            b.style
        )
    };
    let mut report = Vec::new();
    for b in [
        json!({ "x": 500.0, "y": -300.0, "w": 40.0 }),
        json!({ "x": 10.0, "y": 10.0, "w": 0.0 }),
        json!({ "x": 10.0, "y": 10.0, "w": -20.0 }),
        json!({ "x": 10.0, "y": 10.0, "w": 5000.0 }),
        json!({ "x": 1e300, "y": 1e300, "w": 1e300 }),
    ] {
        report.push(probe(&mut s, "block.place", json!({ "target": tgt, "box": b })));
        let blk = s.doc().unwrap().text().unwrap().slides[6].blocks[1].box_.clone();
        if let Some(bx) = blk {
            assert!((-20.0..=120.0).contains(&bx.x) && (-20.0..=120.0).contains(&bx.y), "{report:?}");
            assert!(bx.w >= 2.0 && bx.w <= 100.0, "{report:?}");
        }
    }
    for px in [0.0, 1.0, 5.0, 4000.0, 1e9] {
        report.push(probe(&mut s, "format.size", json!({ "target": tgt, "px": px })));
        let stored = s.doc().unwrap().text().unwrap().slides[6].blocks[1]
            .style
            .as_ref()
            .and_then(|m| m.get("fontSize"))
            .cloned();
        if let Some(val) = stored {
            let effective_px = if let Some(vw) = val.strip_suffix("vw").and_then(|v| v.parse::<f64>().ok()) {
                vw * 19.2
            } else {
                val.trim_end_matches("px").parse::<f64>().expect("valid fontSize")
            };
            assert!((4.0..=1000.0).contains(&effective_px), "size {val} ({effective_px}px): {report:?}");
        }
    }
    for v in [0.0, 0.01, 50.0, -3.0] {
        report.push(probe(&mut s, "format.line_height", json!({ "target": tgt, "value": v })));
        let lh = s.doc().unwrap().text().unwrap().slides[6].blocks[1]
            .style
            .as_ref()
            .and_then(|m| m.get("lineHeight"))
            .and_then(|v| v.parse::<f64>().ok());
        if let Some(l) = lh {
            assert!((0.5..=5.0).contains(&l), "{report:?}");
        }
    }
    println!("{}", report.join("\n"));
}

fn members(s: &mut Session) -> Vec<(String, Vec<u8>)> {
    s.doc()
        .unwrap()
        .archive()
        .iter()
        .filter(|(p, _)| !p.starts_with(".lythos/"))
        .map(|(p, e)| (p.to_owned(), e.bytes.to_vec()))
        .collect()
}

#[test]
fn every_export_reopens_with_the_same_members_and_is_quick() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = opened();
    for (name, body) in [
        ("notes/a b.txt", b"plain".to_vec()),
        ("notes/it's.js", b"var s = '</script><!-- <script>'; // \xe2\x80\xa8 line separator".to_vec()),
        ("notes/\u{fc}\u{f1}\u{ef}.json", b"{\"k\":\"</SCRIPT>\"}".to_vec()),
        ("notes/binary.bin", (0..=255u8).cycle().take(70_000).collect()),
        ("notes/not-utf8.js", vec![0xff, 0xfe, 0x00, b'a']),
    ] {
        s.execute("archive.add", &json!({ "member": name, "base64": lythos_engine::cmd::base64_encode(&body) }))
            .unwrap();
    }
    let want = members(&mut s);
    for (cmd, file) in [("export.html", "d.html"), ("export.zip", "d.zip")] {
        let to = dir.path().join(file);
        let t = Instant::now();
        s.execute(cmd, &json!({ "to": to })).unwrap_or_else(|e| panic!("{cmd}: {e}"));
        assert!(t.elapsed() < Duration::from_secs(5), "{cmd} took {:?}", t.elapsed());
        let mut r = Session::new();
        r.execute("file.open", &json!({ "path": to })).unwrap_or_else(|e| panic!("reopening {file}: {e}"));
        let got = members(&mut r);
        for (p, b) in &want {
            let found = got.iter().find(|(gp, _)| gp == p || gp.ends_with(&format!("/{p}")));
            assert!(found.is_some_and(|(_, gb)| gb == b), "{cmd}: {p} did not survive");
        }
    }
    let out = dir.path().join("folder");
    std::fs::create_dir(&out).unwrap();
    std::fs::write(out.join("keep.txt"), "x").unwrap();
    assert!(s.execute("export.folder", &json!({ "to": out })).is_err());
    assert_eq!(std::fs::read_to_string(out.join("keep.txt")).unwrap(), "x");
    s.execute("export.folder", &json!({ "to": out, "confirmed": true })).unwrap();
    assert!(out.join("index.html").exists() && out.join("notes/a b.txt").exists());
    assert!(s.execute("export.html", &json!({ "to": dir.path().join("none/x.html") })).is_err());
    assert!(s.execute("export.zip", &json!({ "to": "/" })).is_err());
}

#[test]
fn a_big_deck_exports_without_blowing_up() {
    let mut s = opened();
    for i in 0..10 {
        let body: Vec<u8> = (0..4_000_000u32).map(|k| (k.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        s.execute(
            "archive.add",
            &json!({ "member": format!("fig/{i}.png"), "base64": lythos_engine::cmd::base64_encode(&body) }),
        )
        .unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let t = Instant::now();
    s.execute("export.html", &json!({ "to": dir.path().join("big.html") })).unwrap();
    let html = t.elapsed();
    let t = Instant::now();
    s.execute("file.save_as", &json!({ "path": dir.path().join("big.lys") })).unwrap();
    let save = t.elapsed();
    println!("[stress] 40 MB deck: html export {html:?}, save {save:?}");
    assert!(html < Duration::from_secs(15), "html export took {html:?}");
    assert!(save < Duration::from_secs(5), "save took {save:?}");
}

#[test]
fn a_batch_of_file_changes_is_one_undo_step_and_all_or_nothing() {
    let mut s = opened();
    let before = state_of(&s);
    let n = s.doc().unwrap().history().undo.len();
    s.execute(
        "archive.apply",
        &json!({ "files": [
        { "member": "notes/a.txt", "base64": "aGk=" },
        { "member": "notes/b.txt", "base64": "aGk=" },
        { "member": "README.md", "remove": true },
    ] }),
    )
    .unwrap();
    assert_eq!(s.doc().unwrap().history().undo.len(), n + 1);
    s.undo().unwrap();
    assert_eq!(state_of(&s), before, "one undo puts every file back");
    s.redo().unwrap();
    let mid = state_of(&s);
    let e = s.execute(
        "archive.apply",
        &json!({ "files": [
        { "member": "notes/c.txt", "base64": "aGk=" },
        { "member": "no-such-file", "remove": true },
    ] }),
    );
    assert!(e.is_err());
    assert_eq!(state_of(&s), mid, "a failing batch changes nothing");
    assert!(
        s.execute("archive.apply", &json!({ "files": [{ "member": "index.html", "remove": true }] })).is_err()
    );
}

fn sequence_steps() -> usize {
    std::env::var("LYTHOS_SEQUENCE_STEPS").ok().and_then(|n| n.parse::<usize>().ok()).unwrap_or(80).min(10_000)
}

/// A tiny independent text/history model. The seed and step identify the failing
/// prefix, and the short trace makes it easy to turn that prefix into a fixture.
#[test]
fn seeded_text_history_matches_the_reference_model() {
    let steps = sequence_steps();
    for seed in [0x739f, 0xf16e, 0xace1] {
        let mut rng = Rng(seed);
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let mut text = s.block(0, 0).unwrap().title.clone().unwrap();
        let (mut undo, mut redo) = (Vec::new(), Vec::new());
        let mut trace = std::collections::VecDeque::new();
        for i in 0..steps {
            let op = rng.below(6);
            if trace.len() == 10 {
                trace.pop_front();
            }
            trace.push_back(op);
            let context = format!("seed {seed:#x}, step {i}, recent {trace:?}");
            match op {
                0 if !undo.is_empty() => {
                    s.execute("edit.undo", &json!({})).unwrap();
                    redo.push(text);
                    text = undo.pop().unwrap();
                }
                1 if !redo.is_empty() => {
                    s.execute("edit.redo", &json!({})).unwrap();
                    undo.push(text);
                    text = redo.pop().unwrap();
                }
                2 | 3 => {
                    let before = super::observe(&s);
                    let result = if op == 2 {
                        s.execute("block.text", &json!({"target":{"slide":0,"block":777},"html":text}))
                    } else {
                        s.execute(
                            "archive.apply",
                            &json!({"files":[{"member":"temporary","base64":""},{"member":"index.html","remove":true}]}),
                        )
                    };
                    assert!(result.is_err(), "{context}");
                    assert_eq!(super::observe(&s), before, "{context}");
                }
                _ => {
                    undo.push(text);
                    if undo.len() > lythos_engine::UNDO_LIMIT {
                        undo.remove(0);
                    }
                    redo.clear();
                    text = format!("Édit {i} – {}", rng.next());
                    s.execute("block.text", &json!({"slide":0,"block":0,"html":text})).unwrap();
                }
            }
            let h = &s.doc().unwrap().history();
            assert_eq!(s.block(0, 0).unwrap().title.as_ref(), Some(&text), "{context}");
            assert_eq!((h.undo.len(), h.redo.len()), (undo.len(), redo.len()), "{context}");
            s.take_requests();
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sequence.lys");
        s.execute("file.save_as", &json!({"path":path})).unwrap();
        let mut again = Session::new();
        again.execute("file.open", &json!({"path":path})).unwrap();
        assert_eq!(again.block(0, 0).unwrap().title.as_ref(), Some(&text), "seed {seed:#x}");
    }
}

/// Keep the title and its shot keys together in the model. The engine stores them
/// separately in text.json, stage.json and the page's live listing.
#[test]
fn seeded_shot_history_matches_the_reference_model() {
    #[derive(Clone)]
    struct Card {
        keys: Vec<String>,
        title: String,
    }
    for seed in [0x1234, 0x789a, 0xbbcc] {
        let mut rng = Rng(seed);
        let mut s = super::scene::three_cards();
        let uid = s.doc().unwrap().uid;
        let mut cards: Vec<_> = ["intro", "second", "last"]
            .into_iter()
            .map(|k| Card { keys: vec![k.into()], title: k.into() })
            .collect();
        let (mut undo, mut redo) = (Vec::new(), Vec::new());
        for step in 0..sequence_steps() {
            let op = rng.below(10);
            let i = rng.below(cards.len());
            let key = cards[i].keys[rng.below(cards[i].keys.len())].clone();
            let context = format!("seed {seed:#x}, step {step}, op {op}, key {key}");
            let mut execute = |id, p| s.execute(id, &p).unwrap_or_else(|e| panic!("{context}, {id} {p}: {e}"));
            match op {
                0 | 1 if !undo.is_empty() => {
                    execute("edit.undo", json!({}));
                    redo.push(cards);
                    cards = undo.pop().unwrap();
                }
                2 if !redo.is_empty() => {
                    execute("edit.redo", json!({}));
                    undo.push(cards);
                    cards = redo.pop().unwrap();
                }
                _ => {
                    undo.push(cards.clone());
                    if undo.len() > lythos_engine::UNDO_LIMIT {
                        undo.remove(0);
                    }
                    redo.clear();
                    match op {
                        3 if cards.len() > 1 => {
                            execute("shot.delete", json!({"key":key}));
                            cards.remove(i);
                        }
                        4 if cards.len() > 1 => {
                            let to = (i + 1 + rng.below(cards.len() - 1)) % cards.len();
                            execute("shot.move", json!({"key":key,"to":to}));
                            let moved = cards.remove(i);
                            cards.insert(to, moved);
                        }
                        5 if cards.len() < 10 && cards[i].keys.len() < 5 => {
                            let result = execute("shot.duplicate", json!({"key":key}));
                            let keys: Vec<String> = serde_json::from_value(result["keys"].clone()).unwrap();
                            assert_eq!(keys.len(), cards[i].keys.len(), "{context}");
                            cards.insert(i + 1, Card { keys, title: cards[i].title.clone() });
                        }
                        6 if i > 0 => {
                            execute("shot.join", json!({"key":key}));
                            let joined = cards.remove(i);
                            cards[i - 1].keys.extend(joined.keys);
                        }
                        7 if cards[i].keys.len() < 5 => {
                            let shot = cards[..i].iter().map(|c| c.keys.len()).sum::<usize>();
                            s.stage_nav(uid, shot);
                            let result = s.execute("shot.continue", &json!({})).unwrap();
                            cards[i].keys.insert(1, result["key"].as_str().unwrap().to_owned());
                        }
                        8 if cards.len() < 10 => {
                            let shot = cards[..i].iter().map(|c| c.keys.len()).sum::<usize>();
                            s.stage_nav(uid, shot);
                            let result = s.execute("shot.new", &json!({})).unwrap();
                            cards.insert(
                                i + 1,
                                Card {
                                    keys: vec![result["key"].as_str().unwrap().to_owned()],
                                    title: String::new(),
                                },
                            );
                        }
                        _ => {
                            cards[i].title = format!("Edit {step}");
                            execute("block.text", json!({"slide":i,"block":0,"html":cards[i].title}));
                        }
                    }
                }
            }
            let d = s.doc().unwrap();
            let order: Vec<_> = cards.iter().flat_map(|c| c.keys.iter().cloned()).collect();
            assert_eq!(d.stage().unwrap().order.as_ref().unwrap(), &order, "{context}");
            assert_eq!(d.text().unwrap().slides.len(), cards.len(), "{context}");
            assert_eq!(d.live.shots.len(), order.len(), "{context}");
            assert!(d.live.cur < order.len(), "{context}");
            let mut listing = Vec::new();
            for (card, expected) in cards.iter().enumerate() {
                assert_eq!(s.block(card, 0).unwrap().title.as_ref(), Some(&expected.title), "{context}");
                for (j, key) in expected.keys.iter().enumerate() {
                    let sh = &d.live.shots[listing.len()];
                    assert_eq!((&sh.key, sh.card, sh.same), (key, card, j > 0), "{context}");
                    listing.push(lythos_engine::ShotInfo {
                        key: key.clone(),
                        card,
                        same: j > 0,
                        ..Default::default()
                    });
                }
            }
            // Commands may run several times between page reloads.
            if rng.below(4) == 0 {
                s.stage_ready(uid, listing, 2, vec![]);
            }
            s.take_requests();
        }
    }
}
