# Measuring performance

The initial targets are under 5 ms per Rust edit, 10 ms per undo or redo, 16.7 ms per 60 Hz frame, 150 ms for a repeat save and 500 ms to open the reference file before rendering. The raw export budget is three frames. Report clock measurements separately from deterministic limits on memory and retained data.

Investigate repeatable p95 regressions above 10% on the same machine. Before accepting a slower result, document the same-fixture comparison, renderer, display, warm-up, sample count, worst stalls, rationale and review decision. Keep correctness and retained-buffer bounds independent of clock noise.

## Initial commit compared with the current editor

The baseline is the repository root `3a2bc156a53297b5c96cd519f9d7b2baac765f90`. Both builds used Rust 1.100.1, Cargo's release profile, the same locked dependencies and byte-identical `fixtures/free-decompression-v3.lys` (SHA-256 `225856fa04a94aeaef59e48cc45f82895d459b66f8eb71b8042aa3293327ef03`). The machine was an Apple M5 with 16 GiB of memory, a 10-core GPU and a 3024 × 1964 built-in display running macOS 27.3. Each version had a separate build directory.

### Engine

Run `cargo run --locked --release -p lythos-engine --example measure` to print the raw timings and summary as JSON. The harness sends the same JSON commands to both versions. The initial version's infallible `to_json` needs a return-type adapter. Each process warms up for five trials and then records 50. Run the initial version, current version, current version and initial version in that order three times. These numbers pool 300 observations per operation per version. Each process saves to a fresh temporary directory and checks the reopened text. A text edit is followed by undo and redo, then a display equation update with supplied markup and a verified save. This measures the Rust handlers and excludes KaTeX and rendering.

| Operation in ms | Initial median | Current median | Initial p95 | Current p95 | Initial max | Current max |
|---|---:|---:|---:|---:|---:|---:|
| Open | 1.738 | 1.737 | 1.959 | 1.912 | 2.292 | 2.745 |
| Text edit | 0.257 | 0.166 | 0.292 | 0.185 | 0.333 | 0.266 |
| Equation edit | 0.257 | 0.171 | 0.294 | 0.195 | 0.485 | 0.307 |
| Undo | 1.456 | 1.431 | 1.600 | 1.527 | 1.705 | 1.649 |
| Redo | 1.389 | 1.407 | 1.552 | 1.525 | 1.724 | 1.647 |
| Repeat save | 8.957 | 9.018 | 10.512 | 10.695 | 12.201 | 15.933 |
| Parse text | 0.065 | 0.063 | 0.082 | 0.080 | 0.136 | 0.170 |
| Serialize text | 0.046 | 0.044 | 0.055 | 0.051 | 0.108 | 0.068 |

An earlier run of the same workload exposed a regression. Text and equation edits each took about 14% longer at p95 than the initial commit. The initial code could defer model serialization until the next edit or save. The current engine verifies it before committing history. That guarantee remains in place. The equation scan now skips ordinary HTML without the required class marker, takes one pass over the blocks and borrows existing HTML and stylesheet bytes. Both edit measurements improved in all six paired runs. Small changes in the other operations varied between processes.

### Desktop

Build the self-test app separately from a production release. On macOS run the following commands from the repository root.

```sh
export CEF_PATH="$HOME/.local/share/cef"
export CARGO_TARGET_DIR="$PWD/target/desktop-measure"
cargo run --release --locked -p lythos --features selftest --bin lythos-bundle
app="$CARGO_TARGET_DIR/release/lythos.app/Contents/MacOS/lythos"
python3 tools/smoke.py "$app" interactive
python3 tools/smoke.py "$app" jank
```

To compare runs, keep one JSON file per launch and group them by build. Use either the `measure` outputs or the `interactive.json` files from the packaged runs. The [comparison tool](../tools/compare_timings.py) pools raw observations and computes nearest-rank p95. It rejects mismatched operation sets. Compare the same fixture, profile, transport and resolution.

```sh
python3 tools/compare_timings.py --baseline target/baseline/*.json --current target/candidate/*.json
```

The [interactive scenario](../apps/lythos/src/selftest/interactive.rs) waits for thumbnail work to finish, jumps to shot 12, waits one second and samples four seconds of playback. Travelling into this shot would make it wait for a key after 0.3 seconds, activating the idle frame cap. The test renews Play once a second without seeking, rejects the background frame cap, checks the playing phase and requires the shot clock to advance. It then enters 44 successive formula prefixes, waiting for each renderer reply, and makes 12 title changes with a save after each one. `interactive.json` records every sample. The initial build uses the same probe with its original synchronous Save entry point. The current app calls the interactive background Save entry point.

A host frame measures the interval between editor ticks. A paint measures the interval between distinct stage generations observed by the host. The probe counts repeated ticks and generations skipped between ticks. Equation latency runs from assigning each prefix to receiving a settled reply, including invalid partial commands. Save call time measures how long the UI thread spends in the handler. The current probe times save completion from the request to a clean document, including a check on return for synchronous saves. A background save may finish on disk before the UI notices it.

### First desktop comparison

The earlier probe below checked for a clean document only on the next tick, even when Save had already completed synchronously. Its clean indicator timings include that extra tick. Use the same revision of the probe on both builds. The comparison tool rejects a mix of the two clocks.

Both release bundles used GPU frame transport and a 3200 × 1800 stage. The launch order was initial, current, current, initial, current, initial. Each launch used a fresh fixture copy with its own cache, recent list and recovery directory. The counts show initial / current.

| Operation in ms | Samples | Initial median | Current median | Initial p95 | Current p95 | Initial max | Current max |
|---|---:|---:|---:|---:|---:|---:|---:|
| Editor frame interval | 716 / 720 | 16.648 | 16.655 | 18.635 | 20.041 | 48.248 | 56.903 |
| Stage paint interval | 712 / 672 | 16.648 | 16.673 | 18.635 | 29.514 | 48.248 | 71.932 |
| Equation reply | 132 / 132 | 35.950 | 34.070 | 100.052 | 97.118 | 130.220 | 109.159 |
| Time inside Save | 36 / 36 | 16.889 | 0.330 | 19.805 | 1.346 | 186.320 | 1.491 |
| Save to clean indicator | 36 / 36 | 33.593 | 29.503 | 68.256 | 105.631 | 213.636 | 108.265 |

Median playback stayed close to 16.7 ms per frame. Stage paint intervals exceeded 20 ms for 14 of 712 observations initially and 59 of 672 in the current editor. The p95 for each initial launch was between 18.3 and 19.1 ms. The three current launches measured 25.0, 17.6 and 35.3 ms. Two of the three runs therefore showed less consistent playback. This probe measures both rendering and the host's opportunity to observe a new frame. It does not isolate the cause of the longer gaps.

Save returned control to the editor in under 1.5 ms in all 36 current samples. The clean indicator took longer at p95, which is the second slowest sample with 36 saves. The two slowest current confirmations came from the same launch. The longest single wait occurred on the initial build.

The separate `jank.json` reports command bursts, reloads and time to the next observed paint. Another animation can produce that paint. Neither probe verifies the exact moment when changed pixels reached the physical display. GPU memory, renderer process memory and other hardware need independent measurements.

### Tracing playback and save confirmations

The follow-up used the same Mac, GPU transport, 3200 × 1800 stage, fixture, warm-up and playback interval. Each isolated release build recorded monotonic timestamps in memory and flushed the trace after 48 edit/save cycles spaced at least 150 ms apart. The launch order was candidate, unchanged editor, initial, initial, unchanged editor, candidate. The unchanged editor includes the work in progress before this investigation. The candidate added save notifications, deferred thumbnail work and a trial playback retry. The retry was discarded after testing.

| Measurement in ms | Initial median / p95 / max | Unchanged editor | Candidate |
|---|---:|---:|---:|
| Save handler | 17.15 / 20.52 / 25.30 | 0.36 / 1.63 / 3.05 | 0.25 / 0.34 / 0.45 |
| Request through directory sync | 12.93 / 15.67 / 18.78 | 16.16 / 40.77 / 80.11 | 15.07 / 28.25 / 49.40 |
| Worker finished to UI pickup | synchronous | 11.15 / 50.20 / 65.34 | 3.98 / 16.99 / 18.18 |
| Request to clean state | 17.14 / 20.52 / 25.30 | 34.39 / 89.26 / 113.30 | 22.64 / 40.40 / 72.80 |
| Observed paint gap | 16.72 / 19.87 / 37.56 | 16.71 / 33.95 / 137.30 | 16.82 / 31.22 / 38.53 |

**Save.** Each column covers 96 saves. The initial handler cleared the dirty flag before returning. For background saves, the trace used the end of the editor's acknowledgement. In the ten slowest unchanged saves the worker waited an average of 42.8 ms for pickup. Of that, 40.6 ms overlapped Chromium's message pump, which runs before the editor collects results. Time to publication also varied. In the slowest unchanged save the worker started 24.45 ms after the request, began serialization at 40.74 ms and reached directory sync completion at 80.11 ms. Individual operation percentiles do not add up to an end-to-end percentile.

The worker now publishes its result and wakes the editor directly. The thumbnail page used to keep processing a full rebuild during edits even though the changed shot itself waited for a pause. New thumbnail work now waits for the existing 400 ms editing pause. A shot already in flight finishes normally. This reduced Chromium work between worker completion and pickup from 46.32 to 7.53 ms at p95. The changes were measured together. Fewer thumbnails were ready to embed during the burst, so median output size also changed from 3.62 to 3.47 MB. Verified publication and the saved revision check are unchanged.

**Playback.** The initial and unchanged builds had 12 of 466 and 61 of 412 observed paint gaps over 25 ms respectively. In 59 of those 61 gaps the editor saw the same generation on consecutive ticks. In 32 it subsequently skipped at least one generation. All 479 measured Chromium capture intervals in the unchanged build were under 20 ms, yet the p95 interval between paint callbacks was 31.64 ms. The editor draws the latest texture after pumping Chromium once per tick. Several callbacks in one pump each incur a synchronous GPU copy before Chromium reclaims the source.

The longest 137.3 ms gap included 116.7 ms between leaving the UI and starting the next editor tick, followed by 17.3 ms handling four GPU frames. Drawing the UI itself took under 1 ms at p95. The trace cannot separate host scheduling, presentation waits and other work outside the editor. The wake policy and GPU copy path are shared with the initial commit. There is no evidence here for attributing the difference to one particular commit. A 2 ms repaint request after a repeated frame had per-launch p95 gaps of 33.51 and 17.80 ms, too variable to justify keeping it.

**Follow-up with the retry removed.** In a separate launch with no concurrent builds or tests, the same shot played for twelve four-second windows. The four configurations ran three times each with a one-second warm-up on each jump. The default had 10 gaps over 25 ms in 708 intervals. Allowing two frames in flight had 19 in 700, shortening the browser wake delay from 12 to 8 ms had 15 in 704, and combining the two had 61 in 657. The default remains in use. The host can still miss frames during playback.

The 48 subsequent saves with the default settings illustrate a separate limit. Worker-to-UI pickup remained below 20 ms in every case, but request-to-clean p95 reached 108.99 ms. In the slowest save (142.72 ms) the directory sync alone took 98.01 ms. In another save the synchronous recent-files update took 46.18 ms during acknowledgement. These are distinct from the browser delay. A notification cannot complete an unfinished write. The editor still verifies the archive, syncs the file, checks the readback and syncs the directory after rename.

**Before frame buffering.** Two further launches used the standard 12-save scenario without the event trace or scheduling experiments. Both produced 241 editor ticks during playback. The first repeated one frame and skipped one generation. The second repeated 64 frames and skipped 65 generations. Paint p95 was 19.24 and 36.07 ms respectively. The second launch also logged a Chromium shared-image mailbox error. The log alone does not establish a connection to playback. Across 24 saves the handler had a p95 of 0.41 ms and the time to a clean document had a median of 21.51 ms and p95 of 37.22 ms. These short runs checked the settings used before frame buffering.

### Buffered GPU playback on macOS

When Chromium delivers two paints together, taking only the newest loses one frame. A tick with no delivery then repeats that newest frame. During motion the Mac GPU path now keeps the two newest paints and shows them in order if both are new. The editor can trail by at most one generation. At 3200 × 1800 the extra BGRA texture costs about 22 MiB. Pausing or entering an interactive edit returns to the newest frame.

Two four-second samples per build used the same machine, fixture, shot, warm-up and GPU settings as above. Launch order was buffered, previous, initial, initial, previous, buffered. The previous editor included the save and thumbnail changes. The buffered build here preceded the changes to the audience window and repaint timer.

| Build | Editor ticks | Repeated ticks | Distinct paint intervals | Gaps over 25 ms | Median / p95 / max in ms |
|---|---:|---:|---:|---:|---:|
| Initial commit | 480 | 65 | 413 | 67 | 16.86 / 34.04 / 40.64 |
| Previous editor | 476 | 12 | 462 | 15 | 16.68 / 19.54 / 79.52 |
| Buffered | 479 | 0 | 477 | 4 | 16.64 / 21.21 / 60.96 |

These short runs show fewer long gaps with buffering, though p95 rose from 19.54 to 21.21 ms relative to the previous editor. Results vary by launch. For example, 63 of the initial build's 65 repeats occurred in one launch.

To isolate frame selection from that variation, a separate instrumented release recorded both the latest GPU generation and the selected generation on each of 2,876 editor ticks. This build bound the selected texture before drawing the audience window and requested a fallback repaint after one frame during motion. The run covered twelve four-second windows on the same shot, with a one-second warm-up before each window. The first row models the previous rule on the exact same arrivals. Timing excludes the gaps between windows.

| Selection | Repeats | Skipped generations | Intervals | Over 25 ms | Over 33 ms | Median / p95 / max in ms |
|---|---:|---:|---:|---:|---:|---:|
| Always newest, simulated | 117 | 129 | 2,747 | 126 | 89 | 16.46 / 23.09 / 53.56 |
| Buffered, observed | 4 | 12 | 2,860 | 31 | 9 | 16.40 / 21.03 / 53.56 |

The selected frame was never more than one generation behind. These measurements cover frame selection before drawing. They cannot establish the timing of physical display updates. Buffering cannot fill a gap when the host itself misses ticks. The longest interval spanned 53.56 ms between editor ticks, including 8.32 ms in the Chromium pump. The trace does not identify what delayed the host for the remaining time.

## Earlier debug and memory checks

The earlier debug measurements used revision `c958f52d88a5ab82d90e95eee3f3a4017fe8658f`. The memory results in this section are from that earlier pass. The host was an Apple M5 with 16 GiB RAM running macOS 27.3 with Rust 1.100.1 in the debug test profile. The unchanged Cargo.lock has SHA-256 `8a14a713e3f3169dfe49146d8d905856968ef67bc70a6324e7051a49940f441e`.

- The original second-crash reproduction found zero copies when one was expected. The original standalone player failed the blank-theme and all-hidden cases. Preserve those tests when changing the archive or runtime.
- The initial reference save took 18.11 ms and a single repeat took 12.74 ms. The original 40 MB synthetic HTML export took 426.60 ms, the save took 35.14 ms and the isolated test process peaked at 267,960,320 resident bytes. These are single observations.
- The candidate took 10.70 ms on first save. Over 20 more edits followed by verified saves, median save time was 9.10 ms, p95 was 10.49 ms and maximum was 11.65 ms. The 40 MB test measured 210.53 ms for HTML, 28.59 ms for saving and 223,903,744 bytes peak RSS. Changing host load and sample counts preclude a speedup claim.
- After 1,000 text edits and four replacements of a 300,000-byte asset, the test measured 766,600 estimated undo bytes and 300,000 redo bytes after one undo, plus a 4,096-byte synthetic thumbnail. Closing released the session's asset references and thumbnail. The remaining 512 diagnostics serialized to 48,161 bytes. Static command IDs and fixed-size fields limit record storage to 64 KiB including the last rejection. Allocator overhead and an opt-in replay consumer are separate.
- The new 4K test uses solid-color RGB frames, JPEG quality 90, a text run and a bookmark per page. It checks page order and counts, then reads the PDF for assertions. The test process includes the fake stage and test allocations. CEF and GPU buffers are excluded.

| Shots | Peak owned raw RGB bytes | Compressed image bytes | Final PDF bytes | Process peak RSS bytes | Elapsed seconds |
|---:|---:|---:|---:|---:|---:|
| 10 | 24,883,200 | 2,274,270 | 2,313,698 | 60,604,416 | 21.85 |
| 100 | 24,883,200 | 22,742,701 | 23,133,244 | 90,701,824 | 516.64 |

The two runs overlapped other work to different degrees. Use the byte counts to assess retention. Rerun on an idle machine before making throughput comparisons. Measure each test binary separately with `/usr/bin/time -l` on macOS or `/usr/bin/time -v` on Linux. Cargo prints the test executable path with `--no-run`. Timing Cargo itself also includes build overhead.

```sh
cargo test --locked -p lythos-engine save_of_the_reference_deck -- --ignored --nocapture
cargo test --locked -p lythos-engine a_big_deck_exports -- --nocapture
cargo test --locked -p lythos-ui --lib --no-run
LYTHOS_BENCH_SHOTS=10 cargo test --locked -p lythos-ui --lib four_k_memory -- --ignored --nocapture
LYTHOS_BENCH_SHOTS=100 cargo test --locked -p lythos-ui --lib four_k_memory -- --ignored --nocapture
```
