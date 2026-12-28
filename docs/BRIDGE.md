# Page bridge

The [stage host](../crates/ui/src/stage.rs) identifies a page independently of the document it displays. A live editor page, thumbnail page and frozen export page can exist together. Camera requests, navigation, text editing, typesetting and settling use the shared `StageCommand::wire` adapter. The native adapter sends JSON operations to the [shim](../crates/stage/shim/shim.js). Replies are JSON objects posted to `/__lys/msg`. The [scheme handler](../crates/stage/src/scheme.rs) caps messages at 1 MiB. The [UI decoder](../crates/ui/src/bridge.rs) maps recognized replies to `PageMsg`. Malformed or unknown messages are dropped. An error from the player carries a message for the host.

| Host to page | Page to host | Meaning and matching rules |
|---|---|---|
| Open a page, `goto` | `ready`, `nav`, `time`, `rects` | Resolve the sending page before changing the active document. Shots and cards are zero-based, times in seconds. Several shots can share a card. |
| `edit.begin`, `edit.end` | `text.input`, `text.limit`, `edit.fail`, `edit.ended` | Match `editId` when present. Input includes slide, block and an increasing sequence. Reject obsolete input. The DOM retains text beyond 262,144 UTF-8 bytes for copying or correction. |
| `cam.sample`, `cam.frame` | `cam.sampled`, `cam.framed` | Echo `id`. Framing binds the editor or chat request to page, document revision and shot. Centers and radii are in scene coordinates. Field of view is vertical in degrees. |
| `cam.preview` | Temporary pose | A drag previews a pose without history. The final command uses the same planner. An empty preview clears the temporary pose. |
| `tex.render` | `tex.result` | Match the request ID, page, document revision and source. Inline insertion also checks the active editor and input sequence. Expire unanswered requests after ten seconds. |
| `settle` | `settled` | Echo `id`, return text runs in page coordinates. Export scales those coordinates to the output. The compositor must still deliver a fresh frame with the matching mark. |

On reload the native host keeps the browser and assigns a fresh bridge address. Replies from retired addresses are discarded. After a structural edit or its undo, the engine knows the expected shot keys, card indices and continuation flags. [Stage synchronization](../crates/ui/src/stage_sync.rs) waits for a matching `ready` before releasing queued moves. It ignores `nav`, `time` and `rects` from the previous listing while waiting. Replacing a page script or `stage.json` through the archive commands clears the listing until the page supplies the new one.

For example the host sends `{"op":"cam.frame","id":7,"show":["studio"]}`. The page returns the same ID with the bounding spheres. A superseding request or page replacement invalidates that result. Before capture, the export page must report the same ordered shot keys and card indices as the snapshot, including hidden shots. Export uses separate loading, settling and capture timeouts of 20 seconds and allows 120 seconds for an encoder. Cancellation closes its page. A worker that already owns a buffer may finish privately. Publication requires all planned shots.

The equation strip opens at 80 points, scrolls long source and shares its heading with completions. The preview and actions have separate columns. The panel requests a render as the source changes. While the author types, the stage keeps the last valid markup. A parse failure shows a muted hint after 850 ms if the source is still current. Hovering reveals the diagnostic. A pending edit delays saving. After a failure or timeout, Done and Save can keep the new source beside the last valid markup. A conversion requires a successful render of the proposed source before Accept is enabled.

Keep existing operation names and field units stable. Add optional fields with defaults when introducing a new producer. Update the shim and decoder together. Keep older deck scripts readable and test delayed replies independently of a real browser.

```sh
cargo test --locked -p lythos-ui editing_messages_parse
cargo test --locked -p lythos-ui a_move_asked_while_the_page_reloads
cargo test --locked -p lythos-ui camera_and_settle_wire_messages
cargo test --locked -p lythos-ui framing_matches_origin_lens_request_and_page
cargo test --locked -p lythos-ui only_the_matching_page_and_first_settle_can_advance_export
cargo test --locked -p lythos-stage bridge_messages_need_an_op_and_a_sane_size
```

The page protocol is separate from command automation. Stdio MCP omits commands that require a live shot listing. The adapter returns a tool result with `isError`, human-readable text and an engine `code` on command failure. Examples include `bad_input`, `stale_revision`, `malformed_member` and `disk_conflict`. An unknown tool is a JSON-RPC error. Sidebar tools have their own allowlist and error text.
