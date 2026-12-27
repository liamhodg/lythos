# Contributing to Lythos

Use Rust 1.95 or newer and the committed lockfile. See the [platform setup](../README.md#building). Run `tools/check.sh` before review, then the applicable [browser and desktop checks](TESTING.md). Keep unsafe platform code behind its existing crate boundary. Never put a live provider account, personal presentation or real recovery directory in a test.

## Adding an edit using the text command as an example

1. Register the ID, label, menu, shortcut, parameter help and enabled predicate in the appropriate `cmd::*::specs` list. The default `cmd!` policy is undoable. `noundo` records without undo. `query` does neither. Review the policy fixture in `crates/engine/tests/it/command-policy.txt`. The stdio server exposes the registry. Sidebar tools have a separate allowlist and content guards.
2. Define the typed input and its JSON schema together. `SetBlockText` uses `BlockTarget` and `BlockRef`. Register it in [schema.rs](../crates/engine/src/cmd/schema.rs) and add the typed route to [typed.rs](../crates/engine/src/cmd/typed.rs). The `Action` mapping covers parameterless commands. The JSON adapter accepts both examples below. A string block reference is resolved against the selected slide.

   ```json
   {"slide":0,"block":0,"html":"First line<br>Second line"}
   ```

   ```json
   {"target":{"slide":0,"block":"caption"},"html":"Revised caption"}
   ```

3. Capture `doc.context()` when beginning an asynchronous edit. Resolve a `SlideId` with `doc.slide_id`, then a `BlockId` with `doc.block_id`. The editor builds `Command::SetBlockText(SetBlockText::for_block(id, html))` and calls `session.execute_typed(id.context(), command)`. The JSON caller uses `session.execute("block.text", &params)`. Both reach `Session::dispatch` and `apply_text`. Check kind and target and enforce the 262,144-byte UTF-8 limit. A tag uses plain text and a title or paragraph uses normalized inline HTML.
4. Use `edit_block` to create the **Edit text** undo step. Post a block update or the required reload after success. Update the UI's committed text only after acceptance. Keep a rejected draft available and leave history and queued effects unchanged.
5. Run the tests below. Extend the success and rejection examples for the new operation. Compare the normalized members, undo label, selection, requests, history and saved result. The shared `observe` helper synchronizes a clone so observations cannot mutate the session.

```sh
cargo test --locked -p lythos-engine --test it typed::
cargo test --locked -p lythos-engine typed_text
cargo test --locked -p lythos-engine rejected_edits
cargo test --locked -p lythos-ui --test it save::
cargo test --locked -p lythos text_schema_and_stdio
cargo test --locked -p lythos-engine typed_camera
```

## Camera gestures

Follow `Gesture` in [scene.rs](../crates/ui/src/scene.rs) into [CameraEdit](../crates/engine/src/cmd/scene/camera_edit.rs). Keep a revision-scoped shot handle while dragging. Build a `CameraOp` for each preview and run the same planner when committing on release. The preview sends a temporary camera to the page and leaves history alone. A changed gesture commits once. For JSON callers a keyed camera accepts `{"key":"intro","op":"orbit","dx":5,"dy":1}`. A first edit on an authored camera needs samples from the page.

## Review

Check the [six invariants](INVARIANTS.md), undo label and revision, file roots, error code, renderer requests and both automation surfaces. Include a stale or invalid target, a supported old file and a round trip. Document intentional adapter changes and verify the registered schema and history policy. For new asynchronous messages test duplicate replies, navigation and disappearance of the original page. Keep the existing client working while adding a typed path.
