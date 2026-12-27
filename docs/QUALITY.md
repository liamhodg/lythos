# Quality and release checks

Start with `tools/check.sh`. It needs a Rust toolchain and local loopback access. For Chromium and packaged app checks follow the [test instructions](TESTING.md).

| Question | Guide |
|---|---|
| How does a command reach the renderer and history? | [Architecture](ARCHITECTURE.md) |
| Which tests protect authored work? | [Invariants](INVARIANTS.md) |
| What survives a save or export? | [File format](FILE_FORMAT.md) |
| Which replies can change a document? | [Bridge](BRIDGE.md) |
| What can the page and automation access? | [Trust boundaries](SECURITY.md) |
| How do I extend a typed command? | [Contributing](CONTRIBUTING.md) |
| What was measured and how can I repeat it? | [Performance](PERFORMANCE.md) |

## Local verification

The [performance notes](PERFORMANCE.md) identify the baseline and host. The candidate is a working tree with the same lockfile. Local verification used disposable fixture copies on Apple Silicon macOS. CI is configured separately.

| Check | Result |
|---|---|
| Toolchains | Rust 1.95.0 compiled all targets with all features. Rust 1.100.1 built debug and optimized self-test apps, plus an optimized production app. |
| Rust checks | 539 tests passed with all workspace features on one test thread. Six opt-in tests were skipped. The ribbon timing test previously exceeded its limit during a concurrent desktop run. Formatting, Clippy and rustdoc passed with the locked dependencies. The extended model test passed 2,000 steps for each of three seeds. The parser test passed 10,000 generated cases. |
| Command policies | 115 registered IDs with 87 undoable, 19 recorded without undo and 9 queries. 67 commands have typed schemas, including 20 parameterless actions. The remaining 48 use the legacy object schema. |
| Offline browser | 17 cases passed in offline Chromium with Node 26.15.1 and Playwright 1.62.1, including a real rendered frame and decoded media in every rich theme. |
| Recovery | The baseline lost its offer on the second simulated crash. The candidate passed the regression, fault injection and three packaged launches. |
| Packaged macOS | CPU frames were logged for editing, camera and export. The packaged equation check verifies KaTeX output and both slide 7 conversions. Six GPU launches compared playback, equation replies and saving with the initial version. Earlier GPU checks covered renderer interruption and round trip. The export fixture produced 31 searchable PDF pages with outlines and 31 standalone shots. |
| Production switch | The ad hoc signed production bundle passed deep signature verification and refused the self-test environment variable with exit status 1. |

The [equation tests](../crates/ui/tests/it/equations.rs) cover ten panel layouts across five width and height combinations, clicks on the primary action, a long multiline input and completion selection. The default strip is 80 points high.

No Linux, Windows or Intel macOS runtime results were collected for this candidate. Local checks do not constitute a run of GitHub Actions.

## Release review

Keep the locked dependency graph together. Craft UI, host, keymap, theme and window use the same `8fa4db64` revision. The egui family uses the matching `b9770908` fork across all crates for viewport hooks, rendering, text and clipboard behavior. The winit patch `a517b384` supplies the associated Wayland clipboard and IME fixes. Each fork has a `PATCHES.md` with removal criteria. The lockfile also pins Vectorcraft geometry and path operations at `6b3a6b87`. The stage pins CEF 151.8.1 so the native wrapper and runtime match. Test upgrades separately and keep the previous lockfile and bundle available.

Run `tools/check-sources.sh` to compare all locked Git URLs and revisions with [the source list](../tools/git-sources.txt) and check that the bundled notices mentioned in [attribution](../ATTRIBUTION.md) are present. Review the actual upstream changes and notices before editing that list. This check does not scan advisories or determine licence compatibility.

For each candidate record the commit, lockfile digest, compiler, target, profile, rendering path and known limitations. Archive the JSON smoke results, browser failures, fixture inventory and performance samples. If a format or protocol change breaks compatibility, pause distribution and return to the last matching bundle and lockfile. Preserve the affected deck and recovery folder before attempting conversion. Reproduce with copies, keep an old reader or adapter, and compare reopened members before replacing originals.

The Rust APIs for model serialization and PDF building now return results. The diagnostic journal no longer contains raw parameters. Install a replay sink before issuing commands when full recording is needed. The external command IDs remain stable. Camera edits now reject malformed fields and invalid key indices. PDF jobs fail when compressed images exceed 512 MiB. Multi-file PNG publication uses best-effort rollback. Existing permissive patch clients can opt into rejection of malformed `set` and `unset` with `"strict":true`.

Remaining work includes typed schemas and examples for the other command families, tighter visibility for mutable document state, further separation of asynchronous workflows, wider generated parser and event coverage, a larger compatibility corpus, and repeatable renderer memory and interaction latency measurements. Verify each OS and rendering path independently.
