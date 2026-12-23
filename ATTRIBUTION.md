# Attribution

What Lythos includes that it did not write, with its source and licence.

## DeckCraft

The window's look and widgets are a fork of **DeckCraft** v0.20.0 (`deckcraft-ui-egui`),
https://github.com/storytold/deckcraft, **MIT OR Apache-2.0**. `crates/chrome` carries its theme
tokens, its code-drawn icon set (`icons.rs`, `icons/`), and its ribbon widgets (`widgets.rs`:
big and small buttons, split buttons, groups, rows, dropdowns, spinners, galleries) with every
slide-specific piece removed. The ribbon frame, title bar and status bar in `crates/ui/src/shell.rs`
follow its geometry. The workspace lint set, `rustfmt.toml`, `clippy.toml` and the `[patch]` block
for the egui fork are copied from its workspace. DeckCraft's licence texts are in `LICENSE-MIT` and
`LICENSE-APACHE`, and its dependency notices in `NOTICE`.

## Shared libraries

`craft-ui`, `craft-host`, `craft-keymap`, `craft-theme` and `craft-window` from
https://github.com/storytold/craft-libs at one pinned revision (MIT OR Apache-2.0), and the egui
fork at https://github.com/storytold/egui (MIT OR Apache-2.0).

## Chromium Embedded Framework

The stage is drawn by CEF 151 through the `cef` crate (BSD-3-Clause for CEF, Chromium's own
licences for what it contains). The framework is downloaded at build time and copied into the app
bundle, and is not stored in this repository.

## KaTeX

Equations are typeset by KaTeX 0.15.3 (MIT, `licenses/KaTeX-MIT.txt`), bundled in
`crates/web/assets`. Its fonts (`KaTeX_*.woff2`, SIL OFL 1.1) are inlined into a deck's `katex.css`
when the deck holds an equation. To change the version, replace the files and run
`python3 tools/gen_tex_commands.py`.

## three.js

The 3D scenes of new decks are drawn by three.js r170 (MIT, Three.js Authors), bundled in
`crates/web/framework/lib` with its licence, `three.LICENSE`.

## Inter

The interface font is Inter 4.0 (Regular, SemiBold, Bold) by Rasmus Andersson, SIL Open Font
License 1.1, from https://github.com/rsms/inter/releases/tag/v4.0 . Licence text:
`crates/chrome/fonts/Inter-OFL.txt`.

## Other fonts through dependencies

Ubuntu Light, Hack and Noto Emoji arrive through egui's `epaint_default_fonts` (Ubuntu Font
Licence 1.0, MIT / Bitstream-Vera, OFL-1.1) as fallback faces.

## The reference deck

`fixtures/free-decompression-v3.lys` is the talk the design was drawn around, Copyright (c) Liam
Hodgkinson and coauthors. It is included as test data and is **not** covered by the MIT or
Apache-2.0 licence. The three.js build and typefaces inside it keep their own licences.

## Blank studio template

`crates/web/template/` (File > New): the page's card styles and fonts come from the reference deck.
The faces they embed are listed below. The engine in `crates/web/template/main.js` and
`crates/web/framework/lib/` was written for Lythos.

The templates' text faces are embedded in `crates/web/template/fonts`: TeX Gyre Schola and Latin
Modern (GUST Font License, `licenses/GUST-FONT-LICENSE.txt`), Montserrat (SIL OFL 1.1,
`licenses/Montserrat-OFL.txt`) and Carlito (SIL OFL 1.1, unmodified, `licenses/Carlito-OFL.txt`).

## PDF export

PDF generation uses `pdf-writer` (MIT OR Apache-2.0). Its bundled sRGB ICC profile notice is in
`licenses/pdf-writer/LICENSE-ICC.txt` (CC0 1.0).
