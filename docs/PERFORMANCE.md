# Measuring performance

## Targets and budgets

- **Latency targets:** under 5 ms per Rust edit, 10 ms per undo or redo, 16.7 ms per 60 Hz frame, 150 ms for a repeat save and 500 ms to open the reference fixture before rendering.
- **Deterministic retention budgets:** at most three raw export frames in flight, 512 MiB cap on compressed PDF images, 64 KiB diagnostic journal (512 records + last rejection), and up to ~22 MiB extra BGRA texture at 3200 × 1800 for two-frame buffered macOS GPU playback.
- **Regression bar:** investigate repeatable p95 regressions above 10% on the same machine, fixture, profile, transport and resolution.

## Engine benchmark

```sh
cargo run --locked --release -p lythos-engine --example measure > target/engine.json
```

Warms up for 5 trials and records 50 on `fixtures/free-decompression-v3.lys` (open, text edit, undo, redo, display equation edit, verified repeat save, JSON parse/serialize). Reference release timings on Apple Silicon macOS (300 pooled observations):

| Operation in ms | Median | p95 | Max |
|---|---:|---:|---:|
| Open | 1.737 | 1.912 | 2.745 |
| Text edit | 0.166 | 0.185 | 0.266 |
| Equation edit | 0.171 | 0.195 | 0.307 |
| Undo | 1.431 | 1.527 | 1.649 |
| Redo | 1.407 | 1.525 | 1.647 |
| Repeat save | 9.018 | 10.695 | 15.933 |
| Parse / serialize text | 0.063 / 0.044 | 0.080 / 0.051 | 0.170 / 0.068 |

## Packaged desktop probe

Build the self-test bundle in a separate target directory and compare paired JSON outputs with [compare_timings.py](../tools/compare_timings.py):

```sh
export CEF_PATH="$HOME/.local/share/cef"
export CARGO_TARGET_DIR="$PWD/target/desktop-measure"
cargo run --release --locked -p lythos --features selftest --bin lythos-bundle
app="$CARGO_TARGET_DIR/release/lythos.app/Contents/MacOS/lythos"
python3 tools/smoke.py "$app" interactive
python3 tools/smoke.py "$app" jank
python3 tools/compare_timings.py --baseline target/baseline/*.json --current target/candidate/*.json
```

The [interactive scenario](../apps/lythos/src/selftest/interactive.rs) measures 60 Hz GPU playback on shot 12, 44 incremental LaTeX equation replies and 12 interactive background saves:

- **Interactive save:** handler returns in 0.25 ms median / 0.34 ms p95 (vs. 17.15 ms / 20.52 ms synchronous), with worker notification waking the UI directly and thumbnail rebuilds deferred during active editing.
- **Buffered macOS GPU playback:** holding the two newest GPU paints during motion reduced repeated ticks from 117 to 4 and skipped generations from 129 to 12 across 2,876 editor ticks (16.40 ms median / 21.03 ms p95), trailing by at most one generation and snapping to newest on pause or edit.

## Memory and stress checks

Run single-binary memory checks on an idle machine with `/usr/bin/time -l` (macOS) or `/usr/bin/time -v` (Linux):

```sh
cargo test --locked -p lythos-engine save_of_the_reference_deck -- --ignored --nocapture
cargo test --locked -p lythos-engine a_big_deck_exports -- --nocapture
LYTHOS_BENCH_SHOTS=10 cargo test --locked -p lythos-ui --lib four_k_memory -- --ignored --nocapture
LYTHOS_BENCH_SHOTS=100 cargo test --locked -p lythos-ui --lib four_k_memory -- --ignored --nocapture
```

Reference 4K PDF export retention (JPEG quality 90, fake stage): peak owned raw RGB stays flat at 24.9 MB for both 10 and 100 shots (compressed image bytes scale linearly from 2.27 MB to 22.74 MB, process peak RSS 60.6 MB to 90.7 MB).
