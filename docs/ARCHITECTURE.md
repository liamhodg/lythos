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
        EXPORT["crates/export<br/>standalone HTML · parallel PDF + ToUnicode"]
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
3. **Optional E2E harness:** The 11-module, 31-scenario live-CEF self-test suite in `apps/lythos/src/selftest*` is gated behind `--features selftest` so default release binaries exclude it.
4. **Checked filesystem gateway:** All engine file I/O routes through `lythos_engine::io` and `lythos_engine::file_access` (verified by a static source-audit unit test in `file_access.rs`).

## Core Data & Execution Pipelines

### 1. Unified Command Bus (`Session::execute`)

Every edit from the egui ribbon, keyboard shortcuts, macOS native menus, direct stage drags, the headless CLI (`lythos export|import|mcp`), and the AI sidebar MCP server dispatches through `lythos_engine::Session::execute(id, params)`:

- Validates command enablement (`CommandSpec::enabled`) against the open `DocState`.
- Snapshots `DocState` onto the 200-step undo stack (`Archive` members store `bytes::Bytes`, making untouched member clones `O(1)`).
- Applies mutations to `DeckText` (`text.json`), `StageData` (`stage.json`), or `Archive` members, lazily installing `lythos.js` and idempotent loader/engine hooks on the first edit.
- Emits a queue of `lythos_engine::Request` items (`Block`, `Card`, `Stage`, `Reload`, `Goto`, `Time`, `Key`) consumed by `LythosApp::forward_requests`.

### 2. Off-Screen Rendering & Zero-Copy Frame Pipe

`lythos-stage` hosts up to three isolated off-screen Chromium browsers (`PageRole::Live`, `PageRole::Thumb`, `PageRole::Export`):

- **In-memory serving (`lys://`):** Chromium fetches deck members directly from the in-memory `Archive` through a custom CEF scheme handler with zero temporary files unpacked to disk.
- **Zero-copy GPU sharing:** On macOS, `on_accelerated_paint` hands off a Chromium `IOSurface` that `crates/stage/src/gpu.rs` imports directly into a shared `wgpu::Texture` drawn by egui, falling back to BGRA software buffers on platforms without shared-texture support.
- **Bidirectional JS bridge:** Rust sends typed JSON operations (`goto`, `block.set`, `stage.set`, `edit.begin`, `tex.render`, `cam.preview`, `cam.frame`, `label.pick`, `settle`) via `execute_java_script` to `window.__lysShim` (`crates/stage/shim/shim.js`), and the page replies via `POST /__lys/msg` intercepted on CEF's IO thread.

### 3. Portable Deck Runtime & Editability Levels

Saved `.lys` decks are uncompressed POSIX `ustar` tar archives (with PAX long-path support) that play identically in any standalone browser:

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

### 5. Atomic Save & Portable Exports

- **Atomic verified `.lys` save (`Archive::save`):** Writes priority members first (`index.html`, `text.json`, `stage.json`, `lythos.js`, `katex.css`), preserves untouched members byte-for-byte, verifies the serialized buffer parses back identically, writes to a sibling temporary file, calls `sync_all`, verifies disk readback, preserves file permissions, and atomically renames over the target.
- **Standalone HTML (`lythos_export::html::standalone`):** Bundles every deck member into a base64 JSON table paired with `standalone.js` virtual `fetch`/ES-module shims, opening by double-click offline and reopening losslessly into Lythos via `html::extract`.
- **Searchable PDF (`lythos_export::pdf::build`):** Captures settled stills and DOM text runs across shots, encodes page images in parallel across CPU cores, and writes an invisible `/ToUnicode` searchable text layer with outline bookmarks.
