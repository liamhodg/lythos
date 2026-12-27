<p align="center">
  <img src="docs/banner.png" alt="Lythos" width="900">
</p>

Want to try using AI assistance to make a more impressive presentation with some really effective real time visualisations? Don't one-shot it like I've seen others do, chatbots have no idea what a good presentation is. You need to be able to finetune anything that comes out of an LLM with your own hands rather than just relying on a chat interface. That's where this comes in! Use the chat to make some initial slides, getting broad facets of the visuals to where you want them. Then edit it like PowerPoint.

Lythos (not my name) is an editor designed to make presentations with sophisticated animations using an LLM. It is my own vibecoded tool (partly built on ArtCraft suite code, which is also vibecoded), and hardly a substitute for professional software, but I've found it very useful and maybe others might too. It is written in Rust, for anyone that cares about that.

I'm a maths guy, so equations have first-class LaTeX support. If you are interested in this for purposes other than math and need some other tools, you can try raising an issue, but I don't have the resources to maintain it for anyone other than myself. You can also clone it and tune it to your liking.

## What it looks like

Here's a talk I did with my colleague Chris van der Heide for our NeurIPS 2026 oral with Siavash Ameli ([Free Decompression with Algebraic Spectral Curves](https://arxiv.org/abs/2605.03634)), flying between slides and then clicking straight onto a title to retype it:

<p align="center">
  <img src="docs/tour.webp" alt="The camera moving through a talk, then a title being retyped on the slide" width="900">
</p>

And here's the chat putting together an animated slide with Gemini:

<p align="center">
  <img src="docs/chat.webp" alt="The chat adding a gradient descent slide with a ball rolling down a loss surface" width="900">
</p>

If you'd rather watch them together, there's also [a video of both](docs/lythos.mp4).

## What's in it

- Slides live in a 3D scene and the camera moves smoothly between them.
- Click on text to edit it in place, or drag, resize and restyle blocks by hand.
- Built-in chat backed by your own install and account of Gemini (via [agy](https://antigravity.google/docs/ide/extensions/acp/)), [Codex](https://github.com/openai/codex) or [Pi](https://pi.dev). Switch between them at the top of the chat pane.
- First-class LaTeX equations, inline or display.
- Five starting templates: Parchment, Harbour, Pinboard, Marigold and Bookends.
- PDF import: feed it an existing slide deck and let the agent have a go at rebuilding it in Lythos (definitely double-check what comes out).
- Full-screen presentation mode, presenter view, and export to PDF, images or a single self-contained HTML file.

> [!WARNING]
> **Only Apple Silicon macOS (M-series) and x86-64 Linux builds have been tested.** The Windows code
> type-checks, but neither Windows nor Intel Macs have been built or run, so expect rough edges
> there.

## Building

Build it on whatever machine you plan to run it on. There's no cross-compiling set up.

On any platform you'll need:

- [Rust](https://rustup.rs) 1.95 or newer (`rustup update stable`)
- [CMake](https://cmake.org) and [Ninja](https://ninja-build.org) for the Chromium wrapper
- Git and an internet connection (a few crates come from GitHub, and the first build pulls down
  the Chromium Embedded Framework, which is a few hundred megabytes)

Set `CEF_PATH` to a folder somewhere permanent if you don't want to re-download Chromium every time
you do a clean build, and run `python3 tools/fetch_cef.py` once to populate it (the upstream
`download-cef` 2.3.2 build script hits a 10 MiB limit on Spotify's CEF index when `CEF_PATH` is
empty).

### macOS

```bash
xcode-select --install
brew install cmake ninja
export CEF_PATH="$HOME/.local/share/cef"
python3 tools/fetch_cef.py
cargo run --release --locked -p lythos --bin lythos-bundle
```

That produces `target/release/lythos.app`, ad-hoc signed for your own Mac. Tack on `-- --dmg` if
you want `target/release/Lythos.dmg` (if Pillow is installed via `python3 -m pip install pillow`,
you also get the styled drag-to-Applications window). Make sure you launch the `.app` bundle rather
than the bare binary so Lythos can find Chromium.

### Linux

On Debian or Ubuntu (swap in the equivalent packages on other distros):

```bash
sudo apt install build-essential pkg-config cmake ninja-build git curl libx11-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libgl1-mesa-dev libegl1-mesa-dev libvulkan-dev mesa-vulkan-drivers libgtk-3-dev libnss3 libnspr4 libatk1.0-0 libatk-bridge2.0-0 libcups2 libdrm2 libgbm1 libasound2 libxcomposite1 libxdamage1 libxfixes3 libxrandr2 libxss1 libxtst6 libpango-1.0-0 libcairo2
export CEF_PATH="$HOME/.local/share/cef"
python3 tools/fetch_cef.py
cargo build --release --locked -p lythos
cargo run --release --locked -p lythos --bin lythos-bundle
```

This creates `target/release/lythos-linux` along with a `.tar.gz` archive for your architecture.
Launch it with `./lythos.sh`.

### Windows

Install [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/) with the
"Desktop development with C++" workload, plus CMake, Ninja and Git, then run this from a 64-bit
**Developer PowerShell for VS**:

```powershell
$env:CEF_PATH = "$env:USERPROFILE\.local\share\cef"
python tools/fetch_cef.py
cargo build --release --locked -p lythos
cargo run --release --locked -p lythos --bin lythos-bundle
```

This creates `target\release\lythos-windows` and a zip alongside it. Run `lythos.exe` from inside
that folder.

### Tests

Run the same eight-crate checks as CI with `tools/check.sh`. They need Rust, rustfmt, Clippy and local loopback sockets. The desktop checks also need the Chromium build prerequisites above.

```bash
tools/check.sh
cargo test --locked --workspace
```

See the [quality and release guide](docs/QUALITY.md) for offline Chromium, recovery, packaged app and memory checks.

If you want to see how the workspace crates and runtime pieces fit together, check [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Optional extras

Depending on what you use, you might also want a few command-line tools installed:

| Feature | What you need |
| --- | --- |
| Chat and PDF import | Signed-in install of Gemini via [agy](https://antigravity.google/docs/ide/extensions/acp/), [Codex](https://github.com/openai/codex) or [Pi](https://pi.dev) |
| Pulling images by URL from chat | `curl` |
| Reading text out of PDF attachments | Poppler's `pdftotext` |
| PDF import on Linux and Windows | Poppler's `pdftoppm` on `PATH` (e.g. `poppler-utils` on Debian/Ubuntu) |

### Using Gemini in chat

Gemini is the default chat agent and uses your existing Google sign-in through `agy`, so no API key
fiddling is needed. On macOS, Lythos checks inside `Gemini.app` (`/Applications` or `~/Applications`)
first, and otherwise looks for an ACP-capable `agy` binary on your `PATH`.

If you haven't signed in yet:

```bash
# macOS with Gemini.app
AGY_CLI_DISABLE_AUTO_UPDATE=true /Applications/Gemini.app/Contents/Helpers/agy login
# Linux or macOS with a standalone agy
AGY_CLI_DISABLE_AUTO_UPDATE=true agy login
```

```powershell
# Windows
$env:AGY_CLI_DISABLE_AUTO_UPDATE = "true"
agy login
```

From there, open **Chat**, pick **Gemini**, and choose a model under **Model** (leaving it on
**Default** just uses whatever current Gemini model is available, and any explicit pick is
remembered across restarts, and you can hit **Refresh models** if your account changes). `File > Import` uses
the same agent and model choice.

Just keep in mind that anything you send in chat (messages, pictures, attachments and whatever parts
of your deck the agent reads) goes to your chosen provider under your own account quota. **New
chat** wipes the conversation thread, **Stop** cancels the current turn, and any edits the agent
already made stay on the normal undo stack.

Under the hood, Lythos disables `agy` auto-updates (so macOS app signatures don't get broken),
runs Gemini in a locked-down profile with shell commands turned off, and only approves calls to
Lythos's own deck tools one at a time. (Pi uses a small [extension](crates/ui/src/pi_guard.js) for
the same reason, to keep its file tools inside the deck folder.)

## Caveats on Linux and Windows

- Chromium runs without its process sandbox on Linux and Windows, so only open decks you trust.
- Stage frames are copied over CPU instead of shared directly on the GPU, so heavy animations may
  feel slower than on macOS. Menus live in the in-window ribbon only, and display sleep isn't
  inhibited while presenting.

## Licence

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), whichever you prefer.
Third-party code and fonts are listed in [ATTRIBUTION.md](ATTRIBUTION.md) and [NOTICE](NOTICE).
The example talk in `fixtures/` belongs to me and my coauthors, and isn't covered by these licences.
