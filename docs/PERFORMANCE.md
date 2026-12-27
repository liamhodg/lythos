# Measuring performance

The initial targets are under 5 ms per Rust edit, 10 ms per undo or redo, 16.7 ms per 60 Hz frame, 150 ms for a repeat save and 500 ms to open the reference file before rendering. The raw export budget is three frames. Only the repeat save and raw frame checks below measure these specific limits directly. CPU and GPU rendering, real interaction latency and CEF process memory need separate measurements.

Investigate repeatable p95 regressions above 10% on the same machine. Before accepting a slower result, document the same-fixture comparison, renderer, display, warm-up, sample count, worst stalls, rationale and review decision. Keep correctness and retained-buffer bounds independent of clock noise.

## Measurements

Baseline revision `c958f52d88a5ab82d90e95eee3f3a4017fe8658f`. Candidate measurements below refer to the working tree based on it. The host was an Apple M5 with 16 GiB RAM running macOS 27.3 with Rust 1.100.1 in the debug test profile. The unchanged Cargo.lock has SHA-256 `8a14a713e3f3169dfe49146d8d905856968ef67bc70a6324e7051a49940f441e`.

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
