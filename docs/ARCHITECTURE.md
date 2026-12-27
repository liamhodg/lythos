# Lythos Architecture

Lythos is a native Rust desktop editor for 3D camera-driven HTML/WebGL presentations (`.lys` decks). Its codebase is organized into 10 focused workspace crates with strict dependency walls, compile-time `unsafe` confinement, and a browser-free core test boundary.

## Crate Layering & Boundaries

```mermaid
flowchart TB
    subgraph OS["Native Desktop & Subprocesses"]
        APP["apps/lythos<br/>eframe shell · CLI · cli_mcp · app bundler"]
        PLAT["crates/platform<br/>unsafe quarantine: Finder · CGPDF · sRGB"]
        STAGE["crates/stage<br/>CEF host · lys:// scheme · IOSurface→wgpu"]
        CEF["Chromium Renderer (lythos-helper)<br/>shim.js · lythos.js · Three.js · KaTeX"]
        AGENT["External AI CLI<br/>agy acp (Gemini) · codex · pi"]
    end

    subgraph HEADLESS["CEF-Free Headless Core (unit + integration test boundary)"]
        UI["crates/ui<br/>egui editor · chat_mcp · StageHost trait"]
        CHROME["crates/chrome<br/>theme tokens · vector icons · ribbon widgets"]
        ENGINE["crates/engine<br/>Session · 200-step undo · 115 cmds · camera · guard"]
        EXPORT["crates/export<br/>standalone HTML · ordered PDF + ToUnicode"]
        MODEL["crates/model<br/>DeckText · StageData · HTML/TeX · Level 0-3"]
        ARCHIVE["crates/archive<br/>in-memory ustar tar · atomic save · zip/folder"]
        WEB["crates/web<br/>lythos.js · hold.js · 5 themes · KaTeX fonts"]
    end

    APP --> UI
    APP --> STAGE
    APP --> PLAT
    APP --> ENGINE
    APP -. "selftest" .-> MODEL
    APP -. "selftest" .-> ARCHIVE
    UI --> CHROME
    UI --> ENGINE
    UI --> MODEL
    UI --> ARCHIVE
    UI --> WEB
    UI --> EXPORT
    UI -. "HTTP 127.0.0.1 /mcp<br/>(Bearer token)" .- AGENT
    STAGE --> UI
    STAGE --> MODEL
    STAGE --> ARCHIVE
    STAGE --> WEB
    STAGE <-->|"execute_js / POST /__lys/msg<br/>IOSurface / BGRA frames"| CEF
    ENGINE --> MODEL
    ENGINE --> ARCHIVE
    ENGINE --> WEB
    ENGINE --> EXPORT
    EXPORT --> ARCHIVE
    EXPORT --> MODEL
    EXPORT --> WEB
    MODEL -. "dev" .-> ARCHIVE
```

### Key Architectural Walls

1. **Zero-CEF test boundary:** `crates/stage` is the sole crate using Chromium Embedded Framework (`cef`) runtime APIs (`apps/lythos` also uses `cef::build_util` for `lythos-bundle`). All 8 crates below it (`archive`, `model`, `web`, `export`, `engine`, `chrome`, `ui`, `platform`) build and run their full test suites without Chromium.
2. **`unsafe` quarantine:** Workspace lints enforce `unsafe_code = "forbid"` across 8 of the 10 crates. Only `crates/platform` (macOS AppKit/CoreGraphics FFI) and `crates/stage` (CEF raw buffers and macOS Metal/`IOSurface` sharing) relax this to `unsafe_code = "deny"`, requiring explicit, documented `#[allow(unsafe_code)]` blocks.
3. The live-CEF self-test suite in `apps/lythos/src/selftest*` is gated behind `--features selftest` so default release binaries exclude it.
4. Commands check file authority through `lythos_engine::file_access` and use the `io` gateway or archive operations. A source audit in `file_access.rs` checks command implementations. AutoRecover owns a separate application data directory. It writes, lists and removes its own files directly. An explicit `file.recover` still requires authority over both the requested file and its note.

## Ownership

| Responsibility | Current owner |
|---|---|
| File and tab decisions | `LythosApp`, [DocumentSaves](../crates/ui/src/documents.rs) and [engine save jobs](../crates/engine/src/save.rs) |
| Draft, selection and acknowledgment | `Editing` with event and focus routing in `LythosApp` |
| Page routing and renderer recovery | `LythosApp` over `StageHost`, plus `Thumbs` and scene requests |
| Undo and redo | `DocState` history and `Session` transactions |
| Backup and adoption | `Recovery` in the engine |
| Child process, queue and staged files | `Chat` and the sidebar MCP adapter |
| Frozen export, capture and encoding | `ExportJob` with page lifetime managed by the app |
| Presentation and audience window | Presentation state in the UI and native window host |

The app still coordinates several owners directly. See [the contributor guide](CONTRIBUTING.md) for the text and camera paths.

## Core Data & Execution Pipelines

### 1. Unified command bus

The ribbon, keystrokes, native menus and automation share the command registry. History flags describe undo and recording. A query such as `export.html` may still write a file.

1. `Session::execute` accepts JSON. `execute_at` checks an expected document and revision first. `start_document` handles new, open and recovery before a document context exists. `execute_typed` accepts a context and a [command](../crates/engine/src/cmd/typed.rs) for navigation, selection, edits, equations, formatting, archive operations, camera changes, saving or export. Both paths share registry availability checks in `dispatch_owned`. The typed operations and JSON handlers share the same mutation logic.
2. An undoable handler validates input and enters `Session::edit`. The engine synchronizes pending models and snapshots the archive and selection. Cloning the entry map copies paths and shares member bodies via `Bytes`. The work grows with the number of members.
3. The handler edits the document. Serialization writes into an archive copy. If the closure or synchronization fails, the engine restores the snapshot and selection, reparses, and preserves redo, revisions and pending requests. An invalid `stage.json` stays in the archive with a diagnostic. Only an absent stage can be created automatically. Reset removes the damaged member as an explicit undoable edit.
4. A successful edit pushes an undo entry, clears redo and increments the revision. The undo stack keeps at most 200 steps with a 256 MiB retained-member budget, always allowing the newest step. Undo and redo swap content and selection, keep the current path and advance the revision. Handlers that detect a no-op before `edit` can omit history. Consecutive equation edits may join one step on the same block. A save, undo or redo ends that group. The byte charge uses the first snapshot and the most recent committed contents.
5. Handlers queue renderer requests after successful edits. `LythosApp::forward_requests` delivers them. The registry keeps 512 successful diagnostic records and the latest handler rejection separately. Each record includes command ID, context when available, input byte count and outcome. Full parameters go only to an optional synchronous replay sink. An observer that retains parameters owns their lifetime and sensitivity. Check `replay_status()` after draining saves. If another command overtakes an unfinished save, the stream ends at the last ordered command and reports `Incomplete`.

`EngineError::code` is the automation boundary. Archive and model errors retain their original sources. The UI offers overwrite only for a changed-on-disk conflict on the same document. Session accessors expose shared document references. The engine owns mutations and rollback. A standalone `DocState` can still be constructed and edited for imports and tests.

### 2. Off-screen rendering and frame delivery

`lythos-stage` hosts up to three isolated off-screen Chromium browsers (`PageRole::Live`, `PageRole::Thumb`, `PageRole::Export`):

- **In-memory serving (`lys://`):** Chromium fetches deck members directly from the in-memory `Archive` through a custom CEF scheme handler with zero temporary files unpacked to disk.
- On macOS, [the GPU frame handler](../crates/stage/src/gpu.rs) imports Chromium's `IOSurface`, copies it into an owned texture and waits for the copy before the callback returns. The browser can immediately reclaim its surface. Other platforms and `LYTHOS_CPU_FRAMES` use BGRA software buffers.
- During motion, if another paint would overwrite an unseen frame, the live page uses a second texture. The editor selects the older of the two newest unseen frames and keeps one for the next tick. The frame metadata, texture, capture and presentation hold all refer to that selection. The audience viewport draws after the selected texture is bound. Idle and interactive editing paths use the latest paint and release the spare texture.
- **Bidirectional JS bridge:** Rust sends typed JSON operations (`goto`, `block.set`, `stage.set`, `edit.begin`, `tex.render`, `cam.preview`, `cam.frame`, `label.pick`, `settle`) via `execute_java_script` to `window.__lysShim` (`crates/stage/shim/shim.js`), and the page replies via `POST /__lys/msg` intercepted on CEF's IO thread.

The live page owns the editable DOM. The host tracks the document revision, edit ID, input sequence and confirmed text. A rejected commit blocks operations that would leave the draft. An over-limit paste stays in the page and sends a small `text.limit` message. A subsequent valid input makes the draft eligible for retry. The page and the host both ignore confirmations from an older edit.

Framing records the originating UI or chat operation, page, document revision, shot key and request ID. A newer request supersedes the older one. Navigation and reloading invalidate the request. Fitting and applying a path use the same lens. Automatic framing clears previous vertical shift and uses the requested horizontal shift. A push-in deliberately moves closer after the initial fit and may crop the subject.

### 3. Portable Deck Runtime & Editability Levels

Saved `.lys` decks are uncompressed POSIX `ustar` tar archives (with PAX long-path support) that can be exported to a standalone HTML player:

| Level | Requirement | Unlocked Capabilities |
|---|---|---|
| `0 · PlayOnly` | `index.html` present | Stage playback, fullscreen presenting, PDF and HTML export |
| `1 · Text` | Valid `text.json` with `slides` | Inline text editing, formatting, LaTeX equations, boxes, pictures, CSS styles |
| `2 · Scene` | `app.js` has `lythos-hook` or ordered engine anchors | 3D camera keyframes (`camera.rs`), shot order/timing, 3D labels, object removal |
| `3 · Code` | Source/module deck (`src/main.js` + `package.json`) | Detected by `lythos-model` and reserved for future source-project support in v1 |

### 4. AI Chat Sandbox & MCP Servers

Lythos intentionally separates its two Model Context Protocol servers:

- **`apps/lythos/src/cli_mcp.rs` (`lythos mcp`):** Headless stdio JSON-RPC server exposing every `Session` command directly for external automation.
- **`crates/ui/src/chat_mcp.rs` (Chat Sidebar):** Per-turn `127.0.0.1` HTTP JSON-RPC server authenticated by a 128-bit `getrandom` Bearer token. Editable deck text files (excluding vendored `lib/three.js` and `three.js`) are unpacked into a private `0700` `TempDir` for `Gemini` (`agy acp`), `Codex`, or `Pi`. Before read/view tools (`list_slides`, `goto_slide`, `screenshot`, `render_shot`, `frame_group`, `read_slide`) and at turn completion, `_sync` diffs the folder (and mutating tools flush pending edits first), checks each edited file against `lythos_engine::guard::file_problems` (while `run_command` validates whole-deck invariants via `lythos_engine::guard::deck_problems`, rejecting uneditable text smuggled into JS, CSS, or SVG), and applies accepted changes via `archive.apply` as a single undoable edit.

The scratch copy records shared base bytes and a revision per member. Sync first commits pending text, synchronizes models, then reads one proposed change set. Failed scans abort the batch. The guard examines those exact bytes. Unchanged scratch files follow manual changes, identical changes converge without history, and divergent changes to the same file pause the whole batch. Missing files participate in the comparison. The engine checks the expected context again at apply. A conflict leaves the proposal available to retry or discard. Content guard refusals retain the existing per-file behavior and are reported separately.

### 5. Atomic Save & Portable Exports

- **Atomic verified `.lys` save (`Archive::save`):** Writes priority members first (`index.html`, `text.json`, `stage.json`, `lythos.js`, `katex.css`), preserves untouched members byte-for-byte, verifies the serialized buffer parses back identically, writes to a sibling temporary file, calls `sync_all`, verifies disk readback, preserves file permissions, and atomically renames over the target.
- Interactive Save freezes an archive and records the document, revision, resolved destination, write scope and file stamp. Only one job per document or resolved destination can run. The worker rechecks the destination before writing and immediately before rename. The stamp uses size and modification time. This cannot detect an external change with the same stamp or eliminate the interval between the final check and rename. The worker publishes its result before requesting a repaint of the editor. The UI collects ready results without waiting for thread exit and waits for outstanding saves on quit. A successful save of an older revision updates the path and saved revision while preserving newer edits and their recovery copy. Command-line and automation saves still wait for verification.
- AutoRecover waits for ten quiet seconds and spaces successful writes by at least sixty seconds. Each generation uses a fresh deck path. After archive verification it flushes a temporary note, publishes the note by rename and reopens the pair through discovery. Only then may it retire the previous pair. Startup prefers the highest valid generation for each identity, accepts older notes and ignores incomplete pairs. Recovery adopts the pair until verified replacement, manual save or intentional discard. A failed write keeps the warning visible and schedules a retry after fifteen seconds.
- Standalone HTML embeds the original members, excluding the thumbnail cache. The player resolves files in memory. For an older recognized engine the file also carries two hook insertion points. Only the running script receives those hooks. Missing optional stage data is allowed. Missing text and malformed data name the failing member. Hidden shots are removed before playback, with a non-navigable empty state when none remain. Hidden content is still extractable when the HTML is reopened.
- PDF and PNG export freeze shot choices, times, titles and settings, and publish the archive at an export-only origin. The UI thread owns CEF, waits for a matching settle mark and checks held frames for stability. A job moves from Loading to Ready, then through Settling, Capturing and Encoding for each shot. A single worker slot applies backpressure before another raw RGB frame is copied. PNGs are staged beside the destination and rollback attempts to restore prior files on publication failure. PDF retains ordered compressed images with a 512 MiB image limit and assembles a searchable document with bookmarks. The final PDF buffer is additional memory. A canceled worker can finish privately but cannot publish output.

See [Quality and release checks](QUALITY.md) for reproduction steps, measurements and remaining work.
