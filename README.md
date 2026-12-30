<p align="center">
  <img src="assets/app-icon/hicolor/128x128/apps/com.localvector.app.png" width="96" height="96" alt="Local Vector icon: a white bezier curve with two solid anchor nodes on a teal tile">
</p>

<h1 align="center">Local Vector</h1>

<p align="center">
  A vector illustration app. Offline, no account, written in Rust.<br>
  <a href="https://github.com/Styx-Studios/Local-Vector/releases/latest">Download</a> ·
  <a href="ROADMAP.md">Roadmap</a> ·
  <a href="#where-it-comes-from">Where it comes from</a> ·
  <a href="#how-it-is-made">How it is made</a>
</p>

<!-- screenshot: a document open on the canvas, with the tool column, the control bar and the layers panel; dark and light -->

## What it does

- Draw and edit paths with the Pen, Curvature, Pencil and brush tools, down to anchors and handles;
  join, cut, erase and reshape them, and give a stroke a variable width along a path.
- Combine shapes with the Pathfinder operations, the Shape Builder and Live Paint. Draw with the
  line, arc, spiral, grid, rectangle, rounded rectangle, ellipse, polygon, star and flare tools.
- Paint with flat color, gradients and patterns, keep several fills and strokes on one object, and
  use swatches, brush and symbol libraries, opacity masks and clipping masks.
- Add live effects and raster effects, and turn tone into vector dots with Vector Halftone.
- Set type: point, area and on-path text, character and paragraph styles, fonts with shaping and
  bidirectional layout, and variable-font axes.
- Lay out with layers, groups, artboards, ruler and smart guides, saved views and slices.
- Place files as linked or embedded art, relink them, and place `.txt`, `.rtf`, `.docx` and `.doc`
  files as area text.
- Package a document with its links and the fonts its type uses.
- Trace a bitmap into paths with Image Trace, build charts from data with the graph tools, and run a
  data merge from a CSV with variables and data sets.
- Make 3D art from paths: revolve, extrude, inflate and rotate surfaces, with lights.
- Print with bleed, printer marks, tiling and separations, to a printer or to a print-ready PDF or
  PostScript file.
- Export artboards, layers, assets or the selection, at several scales at once. Save for Web writes
  an optimized web image, or one per slice with an HTML page placing them.
- Undo without a limit, and get unsaved work back with Data Recovery after a crash, or after Windows
  shuts down with the app open.
- Drive all of it from the command line, the JSON control channel or MCP
  ([docs/mcp.md](docs/mcp.md)), and extend it with resource-limited WebAssembly plug-ins.

What works well, what is weak and what is planned is in the [roadmap](ROADMAP.md).

### Keyboard only and screen readers

`Tab` and `Shift+Tab` walk every control of each dialog, and `Space` or `Enter` activates the focused one; a test
walks them on every change, so a control in a dialog that Tab cannot reach fails the build. Controls announce a
name and a role to screen readers through AccessKit (UI Automation on Windows, AT-SPI on Linux). We have not yet
run the app end to end with NVDA, Narrator or Orca: if something reads wrong or cannot be reached, please open an
issue.

`Ctrl+Tab` and `Ctrl+Shift+Tab` go through the open documents, as `Ctrl+F6` does. With the cursor in a field
they and `Ctrl+W` take what you typed there first. While a menu, a dialog or the command
search is open, no key reaches the artwork behind it.

The exception is the main window with no dialog open: there `Tab` shows and hides the panels, or goes to the Type
tool, so it does not move the keyboard focus to the menu bar, the panels or the update card; the same test only
checks their names. Drawing and editing on the canvas needs a pointer, and the artwork is painted and not announced
object by object.

## Formats

| | Formats |
|---|---|
| Native | `.vectorcraft` (versioned, compressed JSON with the images inside; older `.drawcraft` files still open) and `.vctemplate` templates |
| Opens | SVG, SVGZ, PDF, `.ai` and `.ait`, EPS and PostScript, DXF, EMF, WMF, PNG, JPEG, GIF, WebP, TIFF, BMP, Targa, PSD and PSB (the merged image), PCX, JPEG 2000, and Affinity `.af`/`.afdesign`/`.afpub` (recognized by its content) |
| Saves and exports | `.vectorcraft`, `.vctemplate`, SVG, SVGZ, PDF, PDF-compatible `.ai`, EPS, DXF, EMF, WMF, PNG, PNG-8, JPEG, GIF, WebP (lossless), TIFF, BMP, Targa, PSD (each layer a pixel layer, or one flat image) and `.txt` |

- A PDF opens as editable art, not as a picture.
- The `.ai` we write is a PDF by default: any PDF reader opens it, and Local Vector reopens it
  exactly because the native document travels inside. A `.ai` or PDF written by another editor opens
  as art, and the editing data it carries (layers, groups, names, artboards) is read as far as this
  app supports it; the warnings name what could not be read.
- `.ait` templates are written only by Save as Template, never by an export.
- File ▸ Open also accepts the other file names of PostScript, PNG, BMP and PSD files (`.epsf`,
  `.pns`, `.dib`, `.rle`, `.pdd`).
- An export can take one artboard, a layer, an asset or the selection, one or more scales or PPIs,
  and a preset.

## Network and privacy

- Your documents never leave the computer.
- When the app starts, in the background, it asks GitHub whether a newer release exists; Help ▸ Check
  for Updates runs one by hand. The startup check runs once per launch, and "Check for updates at
  startup" in Settings turns it off.
- There is no AI in the app: no chat, no provider, no key. Agents drive it the other way round: an
  assistant you run yourself (any MCP client, or the CLI) can draw, edit and export through
  `localvector-cli mcp` ([docs/mcp.md](docs/mcp.md)). Nothing is sent anywhere unless your own
  client sends it.
- No account, analytics or crash reporting.

Security notes, all checkable in this repository:

- No C or C++ image, font or PDF library reads the files you open: the readers, the renderer, the
  text stack and the exporters are Rust.
- The update's TLS is rustls with the pure-Rust RustCrypto provider; `deny.toml` bans `ring`,
  `aws-lc-rs` and `aws-lc-sys`, so the build cannot pull in C or assembly cryptography.
- The document, format, renderer, text, PDF and tool crates declare `#![forbid(unsafe_code)]`, and
  the workspace denies `unsafe` for every crate by default. In the desktop shell it appears only
  where the app calls the system (font lists, color spaces, stylus input, menus, clipboard).
- Releases are built by GitHub Actions from a tagged commit with locked dependencies. CI runs
  `cargo-deny` (advisories, licenses, bans, sources), and no dependency comes from a git URL.
- Documents are saved to a temporary file and then renamed over the target.

## Download

Windows 10 version 1709 or later, or Windows 11, 64-bit: `.msi` installer or portable `.zip`. Linux (x86_64): `.AppImage`, `.deb`,
`.rpm`, `.tar.gz` or an Arch package. All in
[Releases](https://github.com/Styx-Studios/Local-Vector/releases/latest). The scripts in
[`packaging/`](packaging) also build Windows x86 and ARM64, macOS and FreeBSD packages, which the
release workflow does not publish.

No particular graphics card is needed. On Windows the window is drawn with Direct3D 12, through OpenGL
where the card has no Direct3D 12 driver, and on the processor where there is neither, which is slower.
If none of them can open the window, a message says so and what to try.

Releases carry a `SHA256SUMS.txt`, and the updater refuses a file that neither GitHub's per-file
digest nor that list vouches for. To check a download yourself, compare its hash with the file's line
there (`sha256sum <file>` on Linux, `Get-FileHash <file>` in PowerShell).

## Where it comes from

Local Vector is a fork of [VectorCraft](https://github.com/storytold/vectorcraft) by
[ArtCraft](https://getartcraft.com), licensed MIT or Apache-2.0. The vector engine is their work: the
document model, the path booleans, the CPU renderer, the text stack and the core file readers and
writers. The tree started at their commit `683abdb2d` (2 November 2026).

**Why a fork.** We wanted a set of desktop apps that look and behave the same, update and sign the
same way, and follow our own priorities: Windows and Linux first, files that stay local, agents able
to drive every app, and a tree we can steer without asking the upstream to change direction.

We also wanted "written in Rust" to hold for everything the app runs, not only the engine. Here
the updater and every other network path use pure-Rust cryptography (RustCrypto), and `ring` and
`aws-lc`, which contain C and assembly, are banned in `deny.toml`.

**What changed here:**

- Name, icon and app identifiers.
- The shell shared by all Local apps: Help ▸ Search Commands (`Ctrl+Shift+/`, `Cmd+Shift+/` on
  macOS), Automatic/Light/Dark themes, and the update card.
- Our own updater and release pipeline.
- TLS moved to the pure-Rust provider (RustCrypto).
- Live automation of the open app goes through `craft-mcp`, shared by every Local app; its loopback port asks for
  a token: a new random one on every run, unless you choose it.

**What we still take from upstream:** fixes that matter to us (crashes, data loss, security, file
compatibility), reviewed one by one and adapted; new features and UI changes are not merged
automatically. Each sync is recorded in [docs/UPSTREAM-SYNC.md](docs/UPSTREAM-SYNC.md).

**How behavior is decided.** Formats are written from published specifications (PDF, PostScript,
SVG, DXF, TIFF, PSD) and from files users send us. We never run, automate or measure a commercial
editor to copy what it does.

## How the app is built

| Part | What it holds |
|---|---|
| `crates/` | the engine: document model, file formats (SVG, PDF, EPS, DXF, metafiles, Affinity), path operations, renderer, text, tools, trace, 3D, effects, the MCP server and the WebAssembly plug-in host. The UI crate is `crates/ui-egui` |
| `apps/localvector` | the desktop app |
| `apps/localvector-cli` | the command-line tool, the JSON control channel and `localvector-cli mcp` |
| `libs/` | the forked or vendored libraries (egui, winit, the pure-Rust TLS provider) and the shared craft libraries |
| `packaging/` | installers and icons |
| `xtask/` | the local checks (`cargo xtask ci`) |

The design notes are in [docs/architecture.md](docs/architecture.md).

## Build from source

Rust 1.95 or newer.

```sh
git clone https://github.com/Styx-Studios/Local-Vector
cd Local-Vector
cargo run --release -p localvector   # the app
cargo xtask ci                       # fmt, clippy, tests and the app's gates
```

The Japanese and CJK fonts are vendored under `assets/craft-fonts/`, so the official builds need no
network. A build without `CRAFT_FONTS_DIR` compiles and uses the system's fonts.

## How it is made

Local Vector follows the same rules as every Local app: local files and no account, Rust only
(including the UI and the cryptography), one self-contained repository per app, forks with selective
sync, governed dependencies, releases built from a tag, and MCP so agents can use the app.
Most of the code is written by AI coding agents from written plans,
reviewed by the maintainer and held to the same checks and CI. The reasons for each decision:
[How we make the Local apps](https://github.com/Styx-Studios/.github/blob/main/profile/README.md#how-we-make-the-local-apps).

## License

MIT or Apache-2.0, at your option ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)),
third-party notices in [NOTICE](NOTICE), per-asset credits in [ASSETS.md](ASSETS.md) and
[ATTRIBUTION.md](ATTRIBUTION.md).
The upstream authors' credit is in NOTICE and in the upstream copyright line of LICENSE-MIT. The app
icon is original artwork made for the Local suite; its files are in
[`assets/app-icon/`](assets/app-icon/README.md). Release builds embed the fonts of
[craft-fonts](https://github.com/storytold/craft-fonts/blob/main/ATTRIBUTION.md) (SIL Open Font
License 1.1).
Other Local apps: [the full list](https://github.com/Styx-Studios).
