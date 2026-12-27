# Trust boundaries in Lythos

## Opening and sharing

A deck can contain executable HTML and JavaScript. Opening it runs that code in Chromium. Only open trusted decks. The Linux and Windows builds disable the Chromium process sandbox. The [archive parser](../crates/archive/src/lib.rs) checks paths, entry types and sizes. The [scheme handler](../crates/stage/src/scheme.rs) serves in-memory archive members under a document-specific host. The app injects its own shim. A valid archive or bridge message does not establish that the author is trustworthy.

Hidden cards remain in the editable file and standalone HTML. Bundle only content intended for the recipient. Diagnostic records omit raw command arguments. A supplied replay sink receives full parameters and can retain personal text, paths and media. Keep smoke logs and screenshots private when using personal input.

## Local and automated writes

- The UI asks for a destination. The engine checks file access, compares the existing source stamp when saving in place, and verifies the replacement. This check cannot exclude changes by another process between inspection and rename.
- The stdio MCP server exposes the command registry. [Automation roots](../crates/engine/src/file_access.rs) constrain reads and writes separately when configured. With no roots the engine has ordinary process access. The gateway resolves links and checks whole path components. A thread-local scope must be established again on a worker. The gateway does not protect against a separate process racing the path check.
- Automatic recovery manages an application-owned directory outside ordinary user-directed command paths. Keep that directory private. A manual `file.recover` checks access to the archive and matching note before adoption. The original destination remains subject to save checks. A test can use `LYTHOS_RECOVER_DIR` to isolate this state.
- The sidebar creates a per-turn loopback MCP endpoint with a random bearer token and a 4,000,000-byte request body limit. The UI allows a subset of commands. It stages eligible text files up to 1,500,000 bytes in a temporary workspace. The content guard and member conflict check examine the proposed bytes before commit. File editing permissions of an external provider also depend on that provider's own configuration.
- A message can carry up to ten attachments of at most 32 MiB each. The UI copies attachments under distinct names outside the editable deck directory. Share only files the provider is allowed to read. The sidebar checks which shared pages and attachments its tools may open.

## Native code

Keep CEF callbacks and platform handles in the stage and platform crates. In [software paint](../crates/stage/src/osr.rs), the BGRA pointer belongs to CEF. Check the pointer and the product of width, height and four bytes before borrowing it. The borrow ends within the callback. Scheme reads copy at most the requested number of remaining bytes into the callback's output buffer. Keep CEF page operations on the host thread. The export worker owns CPU pixels and receives no live CEF handle. Check macOS surface lifetime and the AppKit main-thread rules whenever changing native wrappers.

```sh
cargo test --locked -p lythos-engine file_access
cargo test --locked -p lythos-engine recovering_needs_the_authority
cargo test --locked -p lythos-ui only_shared_pages_and_attachments_can_be_opened
cargo test --locked -p lythos-stage copy_out_respects_offset_and_size
```
