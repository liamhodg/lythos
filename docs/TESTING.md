# Testing Lythos

## Everyday checks

Run `tools/check.sh` at the repository root. The script prints the toolchain, host and Git revision. It checks formatting, locked tests, Clippy with warnings denied, and documentation with warnings denied for the eight crates that run without CEF. UI tests use a fake stage and local loopback sockets. They need no provider account. The script defaults to two test threads to reduce competition between timed tests.

Run `tools/check-sources.sh` to check the pinned Git revisions and bundled notices. The CI workflow runs the Rust check script on stable and checks the non-CEF crates on Rust 1.95.0. The desktop matrix builds the workspace on macOS, Linux and Windows. All three jobs run formatting, Clippy, workspace tests, self-test feature tests and documentation checks. The weekly and manual runs build all three packages and upload smoke results. They exercise round trips and saving on Windows and Linux, using Xvfb on Linux. macOS runs the full list with CPU frames. Manual dispatch collects engine timing samples.

The weekly job runs longer text and slide history sequences and generated parser cases. To reproduce a failing prefix, use the seed in the test output and set the step count to at least the reported step plus one.

```sh
rustup toolchain install 1.95.0 --profile minimal
cargo +1.95.0 check --locked --workspace --exclude lythos --exclude lythos-stage --all-targets
cargo test --locked -p lythos-engine recovery
LYTHOS_PARSER_CASES=10000 cargo test --locked -p lythos-model --test generated
LYTHOS_SEQUENCE_STEPS=2000 cargo test --locked -p lythos-engine --test it -- seeded_text_history seeded_shot_history
cargo test --locked -p lythos-engine history_stays_bounded -- --nocapture
```

The allocation stress test and timed save test belong on a quiet machine. The conversion diagnostic needs its own input. Signed-in provider tests require an explicit local choice. Keep those tests out of unattended checks.

## Offline player

Use Node 22 and install Playwright in the ignored build tree. The generator calls the engine's production commands and reopens the exports. The browser loads each local URL with networking disabled. Failed cases leave console and request logs plus screenshots next to the HTML.

```sh
npm install --prefix target/browser --no-save playwright@1.62.1
target/browser/node_modules/.bin/playwright install chromium --only-shell
cargo run --locked -p lythos-engine --example offline -- target/offline
NODE_PATH="$PWD/target/browser/node_modules" node tools/offline.cjs target/offline
```

The 18 cases include a blank deck and an edited deck in each of Parchment, Harbour, Pinboard, Marigold and Bookends. The edited decks use the bundled KaTeX via Node, a one-pixel PNG, a 20° lens, a shared card and a hidden card. For each rich theme Chromium compares camera positions and targets at 49 times against Rust samples. The tests save, reopen, export and reimport the decks, compare non-cache members, then use a separate temporary folder for each standalone HTML file. Three visible shots share two cards. One additional case creates a template from an edited multi-card deck, saves and reopens it, then checks the browser’s actual shot order, query-string link, Unicode joiners, label offsets and visibility, imports inside comments and strings, and image decoding through two nested stylesheets. The other seven cases cover speed, hidden first, all hidden, a hidden shot in a group, malformed stage JSON, missing text and a historical scene deck. The reference deck is `fixtures/free-decompression-v3.lys`, about 3 MiB with 12 members, 30 cards and 31 shots. Hidden material remains inside the exported file for reopening. Remove confidential content from the source deck before sharing.

## Desktop

Follow the platform prerequisites in the README. Keep the release build separate from the self-test bundle. These commands use the Apple Silicon macOS layout.

```sh
export CEF_PATH="$HOME/.local/share/cef"
cargo test --locked --workspace
cargo test --locked -p lythos --features selftest
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo run --locked -p lythos --features selftest --bin lythos-bundle
app=target/debug/lythos.app/Contents/MacOS/lythos
LYTHOS_CPU_FRAMES=1 python3 tools/smoke.py "$app"
python3 tools/smoke.py "$app" crash roundtrip
CARGO_TARGET_DIR="$PWD/target/plain" cargo build --locked --release -p lythos --bin lythos
LYTHOS_SELFTEST="$PWD/target/unused" target/plain/release/lythos
```

The last command must exit with status 1 and explain that the self-test feature is absent. On Linux build the app and bundle in the same profile, then pass the packaged executable under `target/debug/lythos-linux/` to the runner. Use an interactive desktop session. The runner needs Python 3, `pgrep` and `ps` for the renderer check.

Every run uses a fresh `target/smoke-*` directory with private copies, caches, recent-file lists, logs, screenshots and JSON results. The three recovery launches share only the recovery directory. The script terminates the first two instances after explicit evidence of a verified backup and an adopted unsaved edit. The third instance saves and reopens it. The renderer test selects a renderer in the test package whose parent is the test process and checks that the deck reloads at shot 6. The timeout is 180 seconds per scenario and 360 seconds for export. Check the recorded frame transport before claiming GPU coverage.
