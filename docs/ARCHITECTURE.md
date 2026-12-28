# Lythos architecture

The desktop app connects the egui editor to Chromium through [`StageHost`](../crates/ui/src/stage.rs). For UI tests, `NullStage` records the same requests without opening a browser. Run [`tools/check.sh`](../tools/check.sh) to check the workspace without the two CEF-dependent packages, `lythos` and `lythos-stage`. The desktop app includes its live browser tests only with the `selftest` feature.

```mermaid
flowchart TB
    subgraph OS["Native Desktop & Subprocesses"]
        APP["apps/lythos<br/>eframe shell · CLI · cli_mcp · app bundler"]
        PLAT["crates/platform<br/>Finder · CGPDF · sRGB"]
        STAGE["crates/stage<br/>CEF host · lys:// scheme · IOSurface→wgpu"]
        CEF["Chromium Renderer (lythos-helper)<br/>shim.js · lythos.js · Three.js · KaTeX"]
        AGENT["External AI CLI<br/>agy acp (Gemini) · codex · pi"]
    end

    subgraph HEADLESS["Editor and deck libraries"]
        UI["crates/ui<br/>egui editor · chat_mcp · StageHost trait"]
        CHROME["crates/chrome<br/>theme tokens · vector icons · ribbon widgets"]
        ENGINE["crates/engine<br/>Session · history · commands · camera · guard"]
        EXPORT["crates/export<br/>standalone HTML · ordered PDF + ToUnicode"]
        MODEL["crates/model<br/>DeckText · StageData · HTML/TeX · Level 0-3"]
        ARCHIVE["crates/archive<br/>in-memory ustar tar · atomic save · zip/folder"]
        WEB["crates/web<br/>lythos.js · hold.js · themes · KaTeX fonts"]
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

Only `stage` and `platform` allow documented exceptions to the workspace ban on unsafe code. See [native code and file access](SECURITY.md) before changing a callback or adding a file operation.

## What a deck can edit

The [model](../crates/model/src/level.rs) classifies a deck by its [archive members](FILE_FORMAT.md). Each level adds to the one above it.

| Level | Additional requirement | Capabilities |
|---|---|---|
| PlayOnly | `index.html` | Playback, presenting and export |
| Text | Parseable `text.json` | Text, formatting, equations, boxes and pictures |
| Scene | Hook marker or ordered anchors in `app.js` | Camera, shot order, timing and 3D labels |
| Code | `src/main.js` and `package.json` | Identifies a source project for future support |

A mismatch between the page’s card count and the parsed slides puts a deck in PlayOnly. The [command registry](../crates/engine/src/cmd.rs) and the engine transaction both enforce that limit. Raw archive repair and history remain available. Reparse and history restoration recheck the active listing.

## From a command to a frame

The ribbon, menus, shortcuts and automation use the [command registry](../crates/engine/src/cmd.rs). `Session::execute` takes JSON. `execute_at` also checks the document and revision, as do [`execute_typed` and `execute_archive`](../crates/engine/src/cmd/typed.rs) for Rust callers. Typed inputs share their handler with the JSON adapter. Archive operations can pass member bytes directly. Each registered command owns a lazily initialized schema. The palette reads it for argument requirements, automation publishes it, and JSON dispatch checks closed objects against it before invoking the decoder. The undo flag distinguishes document edits from commands such as `export.html` that leave the document unchanged.

The [UI command layer](../crates/ui/src/commands.rs) decides which actions must commit pending drafts and which can run in fullscreen. The [inline editor](../crates/ui/src/editing.rs) tracks each draft by document, block and input sequence. It advances the acknowledged text only after the engine accepts an edit. The [document manager](../crates/ui/src/documents.rs) owns save completion, pending closes and inactive code drafts. A tab close targets one document and revision. Quit covers all open tabs. [Stage gestures](../crates/ui/src/input.rs) are reset together on a deck change.

1. [`Session::edit_step`](../crates/engine/src/session.rs) snapshots the archive and selection. It copies paths and shares member bytes. A mutation must serialize successfully before the engine advances the revision, publishes history and queues renderer requests. [These tests](INVARIANTS.md) cover rollback and redo.
2. [`LythosApp::forward_requests`](../crates/ui/src/stage_sync.rs) publishes the synchronized archive once for a batch of changes. It sends incremental updates to the live and thumbnail pages when the runtime supports them. During inline editing the live page already has the draft, so redrawing that block would disturb the caret. The [page bridge](BRIDGE.md) describes draft acknowledgments, camera requests and reloads.
3. The [scheme handler](../crates/stage/src/scheme.rs) serves archive members from memory over `lys://`. On macOS the [frame handler](../crates/stage/src/gpu.rs) copies Chromium’s `IOSurface` into an owned texture before returning control. Other platforms and `LYTHOS_CPU_FRAMES` use BGRA buffers.
4. During motion, if a paint would overwrite an unseen frame, the live page keeps the two newest frames and shows the older first. The audience window, capture and presentation hold use the same selection. Idle and editing paths show the latest paint and release the spare texture.

Undo and redo restore content and selection, keep the current path and advance the revision. [History](../crates/engine/src/history.rs) shares a limit of 200 steps and 256 MiB across undo and redo. It counts unshared archive bytes and retained shot lists. Closer steps take priority, with room for a single oversized step to reverse the last action. Equation edits on one block can share a step until a save, undo or redo.

The [thumbnail renderer](../crates/ui/src/thumbs.rs) keeps a preview visible while a replacement is queued. An edit invalidates the affected [fingerprints](../crates/engine/src/thumbs.rs) so the next save omits those previews until they are ready. Reloading the page requeues an unfinished capture with a new request ID.

Several shots can share one card. The page supplies the original shot order, which can be absent from `stage.json`. [Structural commands](../crates/engine/src/cmd/scene/shots.rs) use `Session::edit_shots` to update the live listing and the archive together. [Undo and redo](../crates/engine/src/doc.rs) swap the listing and current shot with the history entry and discard old measurements. This keeps the next command usable while the page reloads. See the [contributor guide](CONTRIBUTING.md) for worked examples.

## Automation and chat

[`lythos mcp`](../apps/lythos/src/cli_mcp.rs) exposes session commands over stdio. The [chat sidebar](../crates/ui/src/chat_mcp.rs) opens a separate, authenticated loopback server for each turn. It gives the provider a scratch copy of eligible files.

Before reading the deck or applying proposals, chat commits pending text and compares each proposed file with its original and current bytes. Divergent edits to the same member pause the batch for retry or discard. The [content guard](../crates/engine/src/guard.rs) checks proposed bytes before `archive.apply` commits accepted changes in one undo step.

Automation can branch on `EngineError::code`. The live session checks `archive.apply.expected` against the active document and revision. Generated block, shot and label identifiers depend on the edit sequence and existing identifiers. Each open document also has a process-local ID that identifies it across tab changes and asynchronous work.

## Saving and exporting

- [Interactive save](../crates/ui/src/documents.rs) freezes one revision. A [worker](../crates/engine/src/save.rs) checks the destination before writing and again before rename. Only one save can run per document or resolved destination. Saving an older revision leaves newer edits dirty and keeps their recovery copy. The UI waits for outstanding saves on quit. CLI and automation saves wait for verification.
- [AutoRecover](../crates/engine/src/recovery.rs) waits ten quiet seconds (capped at sixty seconds during continuous editing) and spaces successful writes at least a minute apart. The writer verifies each deck and note before retiring earlier copies. If a crash leaves overlapping generations, recovery adopts the newest valid copy and tracks its verified predecessors for cleanup. Failures retry after fifteen seconds.
- [PDF and PNG export](../crates/ui/src/export_job.rs) use a frozen archive on a separate origin. The UI waits for the matching settle mark and stable frames. A single worker slot limits raw frames awaiting encoding. PDF retains up to 512 MiB of compressed images plus the final buffer. A canceled worker cannot publish its output. See [output formats](FILE_FORMAT.md#other-output-formats) for standalone HTML and [release checks](QUALITY.md) for verification.
