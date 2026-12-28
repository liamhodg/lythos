# Lythos files

A `.lys` file is uncompressed POSIX tar with PAX support for long paths. Lythos needs a root `index.html` to open a presentation. The reader accepts one common wrapper directory containing that page. Paths use relative UTF-8 components separated by forward slashes. Unsafe paths and unsupported entry types are reported. With duplicate paths the last member wins. The limits are 10,000 members, 512 MiB per member and 2 GiB for the encoded archive. The size check includes tar headers, PAX records, block padding and end markers. Imports and edits must fit before the archive can be published. See the [reader and writer](../crates/archive/src/archive.rs).

| Member | Role |
|---|---|
| `index.html` | Entry page and loader |
| `text.json` | Optional for viewing an arbitrary page. The stock player expects this object with slides, blocks and optional labels. |
| `stage.json` | Optional scene overrides with `"lythos":1`. Shot keys, order, visibility, shared cards, camera, labels and timing live here. |
| `app.js`, `lythos.js`, styles, libraries and media | Authored scene code, portable runtime and local assets. Contents vary by deck. |
| `katex.css` | Equation styling. Edits that use KaTeX can install the bundled stylesheet. |
| `.lythos/thumbs.json`, `.lythos/thumb-N.jpg` | Regenerable thumbnail manifest and JPEG files |

An untouched member keeps its bytes and timestamp. Container ordering, padding and headers can change. The writer puts the entry page, text, stage, runtime and KaTeX stylesheet first. It retains other existing members in order and sorts additions. Ordinary edits and saves preserve an existing `lythos.js`. Only an explicit `deck.runtime` command upgrades it to the bundled version. A dirty save can prune unused generated KaTeX assets. Thumbnail storage replaces its own manifest and numbered JPEGs.

A block can have a stable string ID or be addressed by position. An editor handle is valid for one document revision and is never persisted. Unknown model fields use flattened maps where supported. When editing an object, preserve unknown fields and write the changed model only. In a shot patch, an omitted `tMax` leaves the value unchanged, a number sets the limit, explicit null clears the authored stop time, and `unset` removes the override.

Missing stage data allows an initial scene edit. Invalid UTF-8, malformed JSON or an unsupported version keeps the original bytes and prevents edits requiring a valid stage. Extract the original with `archive.extract` before repair. Replacing or removing the member is undoable. A valid stage with no remaining overrides can disappear during synchronization. Keep old fixtures and add an explicit conversion path before changing the version.

The editor hashes each non-cache asset once per version of its bytes. Replacing an image, font, stylesheet or script can affect every preview. Shared label text also affects every preview. Card text and shot overrides affect the corresponding shots.

When a scene deck becomes a template, its single title card gets a single visible shot in `stage.json`. Lythos keeps the first scene in an explicit order. If a script supplies the order only during playback, Lythos uses a blank title shot. The original scene code and labels stay in the new archive.

## Other output formats

Folder export and chat stage member names on the destination volume first. If two names resolve to the same file or a file is also required as a directory, staging fails before replacing existing files. Folder publication uses individual renames. A disk error or interruption during publication can leave a partial export.

Standalone HTML stores members in the `lys-files` table, excluding the `.lythos/` namespace. The playback copy can add runtime hooks. The offline resolver loads linked stylesheets and resolves their imports and local URLs from each stylesheet’s directory. The original scene script remains available to the editor. Hidden cards remain extractable. Remove confidential content before sharing. PDF and PNG contain rendered pages and have no editable archive. A PDF is published as one file. PNG exports refuse to replace existing numbered images and attempt to remove newly created images on error. An interruption can leave a partial set.

See the [preservation checks](INVARIANTS.md) and [offline player suite](TESTING.md#offline-player).
