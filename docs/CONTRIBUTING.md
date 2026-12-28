# Contributing to Lythos

Use Rust 1.95 or newer and the committed lockfile. See the [platform setup](../README.md#building). Run `tools/check.sh` before review, then the applicable [browser and desktop checks](TESTING.md). Keep unsafe platform code behind its existing crate boundary. Never put a live provider account, personal presentation or real recovery directory in a test.

## Adding an edit using the text command as an example

1. Register the command in its module's `specs` list. [The registry](../crates/engine/src/cmd.rs) derives parameter help and palette eligibility from each schema. Both `cmd` and `typed` default to undoable edits. Use `noundo` for queries and commands that do not create undo steps. Review the [policy fixture](../crates/engine/tests/it/command-policy.txt). Use Requires::Shots for commands that need a live listing. The stdio server omits those commands. Sidebar tools have a separate allowlist and content guards.
2. Define the input, schema and examples together. For a Rust command such as [SetBlockText](../crates/engine/src/cmd/block.rs), implement [TypedCommand](../crates/engine/src/cmd/typed.rs) and register it with `typed::<SetBlockText>`. Use `cmd` for handlers that take JSON directly, including `block.html` and parameterless actions. Use [schema.rs](../crates/engine/src/cmd/schema.rs) for shared schema builders. The text adapter accepts either of the following forms. A string block reference resolves within the specified slide.

   ```json
   {"slide":0,"block":0,"html":"First line<br>Second line"}
   ```

   ```json
   {"target":{"slide":0,"block":"caption"},"html":"Revised caption"}
   ```

3. Capture `doc.context()` when beginning an asynchronous edit. Keep this context alongside the slide and block indices. The editor builds `SetBlockText::at(slide, block, html)` and calls `session.execute_typed(context, command)`. The JSON caller uses `session.execute("block.text", &params)`. Both reach `Session::enabled_command` and `SetBlockText::run`. Check kind and target and enforce the 262,144-byte UTF-8 limit. A tag uses plain text and a title or paragraph uses normalized inline HTML.
4. Use `edit_block` to create the **Edit text** undo step. Post a block update or the required reload after success. Update the UI's committed text only after acceptance. Keep a rejected draft available and leave history and queued effects unchanged.
5. Run the tests below. Extend the [schema and execution cases](../crates/engine/tests/it/typed.rs) for the new operation. Compare the normalized members, undo label, selection, requests, history and saved result. The shared `observe` helper synchronizes a clone so observations cannot mutate the session.

```sh
cargo test --locked -p lythos-engine --test it typed::
cargo test --locked -p lythos-engine typed_text
cargo test --locked -p lythos-engine rejected_edits
cargo test --locked -p lythos-ui --test it save::
cargo test --locked -p lythos text_schema_and_stdio
cargo test --locked -p lythos-engine typed_camera
```

## Editing slides

Use `Session::edit_shots` for edits that change shot order or card ownership. Resolve a shot to its card before looking up a block. [Rects::block](../crates/engine/src/types.rs) takes both the slide and block index. Test a second command immediately after undo and redo, before the page reports its next listing.

Route UI commands through [commands.rs](../crates/ui/src/commands.rs). Use the registry’s `check_enabled` to share document capabilities between controls and dispatch. A plain `file.close` refuses unsaved edits. After explicit confirmation a client can send `{"discard":true}` with `execute_at` using the original document context. Rust callers can use `close_document` for saved tabs and `discard_document` when discarding changes. Both return a result.

Pass an object to `Session::execute`, using `{}` for commands without arguments. Use `optional` when omission has a default and `required` when the field must be present. For a required but nullable setting, decode `Option<T>` with `required`. For example, `{"name":"--accent","value":null}` clears a palette override. Omitting `value` rejects the edit.

For commands that change or discard files, use `schema::closed` on objects with a fixed set of keys. The dispatcher checks those names against the same schema that automation reads, including nested file changes. Decoders still enforce types and combinations. The [registry tests](../crates/engine/tests/it/typed.rs) check the advertised examples, invalid combinations and unexpected keys.

Each `archive.apply` entry requires a member and one of `from`, `base64` or `"remove":true`. Use `"base64":""` to intentionally write an empty file. A Save As request targeting an existing file returns `destination_exists` unless the caller confirms it with `"overwrite":true`. In-place saves still compare the original disk state, and the save worker checks for changes during the write even with confirmation.

## Camera gestures

Follow `Gesture` in [scene.rs](../crates/ui/src/scene.rs) into [CameraEdit](../crates/engine/src/cmd/scene/camera_edit.rs). Keep a revision-scoped shot handle while dragging. Build a `CameraOp` for each preview and run the same planner when committing on release. The preview sends a temporary camera to the page and leaves history alone. A changed gesture commits once. For JSON callers a keyed camera accepts `{"key":"intro","op":"orbit","dx":5,"dy":1}`. A first edit on an authored camera needs samples from the page.

## Review

Check the [six invariants](INVARIANTS.md), undo label and revision, file roots, error code, renderer requests and both automation surfaces. Include a stale or invalid target, a supported old file and a round trip. Document intentional adapter changes and verify the registered schema and history policy. For new asynchronous messages test duplicate replies, navigation and disappearance of the original page. Keep the existing client working while adding a typed path.
