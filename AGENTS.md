# AGENTS.md — Local Vector

Independent fork of vectorcraft (ArtCraft), rebranded for João's Local suite.
Pure Rust + egui. No account, no telemetry, no dependency on third-party servers.
Vector illustration app: runs natively on macOS, Windows, Linux and FreeBSD.

## How work reaches `main` (common to every Local app)

This repository is one of the Local apps. The suite-wide rules live in the maintainer's private
`dev-notes` repository (`AGENTS.md`, `MEMORY.md`, `docs/git-protocol.md`, `docs/planos/padrao-craft.md`).
**If you are an agent and that repository is not on this machine, stop and ask the maintainer before
changing anything:** the rules below are the summary, not the whole.

- **Never in the main checkout.** Work in a worktree `<root>/worktree-claude/<repo>-<topic>` on a
  branch `claude/<topic>`, created from an up-to-date `origin/main`; push the branch. The main
  checkout stays clean on `main`. Nothing is committed directly to `main`.
- **Commits:** in Portuguese, one intent per commit, no `Co-Authored-By`. Everything published in the
  repository (README, ROADMAP, docs, code comments, this file) is in English.
- **Local gate before every push:** `cargo xtask ci` (format, clippy with `-D warnings`, build, unit
  and kittest tests, the app's own checks, `cargo deny`, the `local-libs` mirror check). Never
  `cargo fmt --all`: it reformats the vendored code in `libs/`. Changed `packaging/`? The gate still
  runs: tests read the `.wxs`, `.desktop` and metainfo files.
- **Release only through `release.sh`** (`Styx-Studios-Crates/scripts/release.sh <app> <branch> <X.Y.Z>`
  in `dev-notes`): it merges the green branch, bumps the version, waits for CI on `main` and pushes
  the tag; GitHub Actions builds and publishes. Never create a tag or a release by hand. Changes that
  do not alter the binary (docs, this file, README, workflows, `deny.toml`) need no release: open a
  pull request from the `claude/<topic>` branch, wait for green CI and merge it; no version bump, no tag.
- **Delivery standard** for code and UI:
  - a clean-context review of each unit before the next one;
  - a test that fails without the change for every bug, and a test for every new function;
    `cargo test` never reads or writes the user's real settings, files or AI connections;
  - UI: a visual pass in light and dark, at the window's minimum width and at about 1100 px, using
    mouse **and** keyboard;
  - accessibility: every new or touched control has a name, the right role and works from the
    keyboard (visible focus, Tab order, Enter/Space, Esc), with an automatic kittest check on the
    AccessKit tree;
  - docs that the change made false (README, ROADMAP, this file) fixed in the same change.
- **Dependencies:** every added, removed or updated dependency needs the committed `Cargo.lock` and a
  line in the suite's dependency inventory (kept in a private repository of the organization). No git dependencies.
- **Shared code** (`craft-update`, `craft-mcp`, `craft-ai-ui`, `craft-icons`, `craft-palette` under
  `libs/craft-libs/crates/`, the fonts under `assets/craft-fonts/`, and `libs/local-ai/` where the app
  has it): these are mirrors of `Styx-Studios/local-libs` and `Styx-Studios/local-ai`. Change them at
  the source and sync; `scripts/check-mirror.sh` fails otherwise.
- **Secrets:** never read, copy or print keys, keystores, passphrases or `.env` files.

## Rules
- **No git sources:** no dependency may point to `git+` (CI checks this).
  Everything comes from crates.io (pinned by the lock) or from `libs/` (vendored).
- **Disk:** on the maintainer's workstation the `target/` policy of `dev-notes` (`MEMORY.md` §4) applies; elsewhere, `cargo clean` when done.

## Structure
- `crates/` — engine and modules (`localvector-*`), in layers L0–L6 (`cargo xtask layers`)
- `apps/localvector` — desktop app + control channel; `apps/localvector-cli` — CLI/MCP
- `libs/` — vendored forks: `craft-libs`, `egui`, `winit`, `winprint.rs`
- `assets/` — icons, fonts (vendored `craft-fonts`), Lucide icons; every file has a
  line in `ASSETS.md`
- `packaging/` — Windows (WiX/MSI), Linux (AppImage/deb/rpm/FHS tar with `install.sh`), Arch (PKGBUILD), macOS, FreeBSD
- `docs/` - architecture, formats, design notes per area, release
- `scripts/check-mirror.sh` — checks the crates and assets (`craft-fonts`) mirrored from `local-libs` against the source (CI and `xtask ci`)
- `xtask/` — build/CI tasks (`cargo xtask ci`, `fmt`, `layers`, `assets`)

## Build
```
cargo build --locked          # debug
cargo test --locked           # tests (the vendored fonts are always included: .cargo/config.toml, same as CI)
cargo xtask ci                # the local gate: fmt, clippy, tests, embedded fonts, assets, layers, cargo-deny, local-libs mirrors
packaging/windows/package.ps1 # MSI + portable (Windows)
packaging/linux/package.sh    # AppImage/deb/rpm/tar (Linux)
```

## Technical rules for the code

### Adobe clean-room (absolute rule, from the project owner)
Adobe forbids reverse engineering in its Terms of Use, including observing a program's inputs and outputs
to recreate it. So:
- Never open, run, automate (COM, AppleScript, ExtendScript, UI automation), screen-capture
  or measure Illustrator (or any other Adobe app), and never compare our output with its output. Do not
  create test files with them, not even "synthetic" ones.
- Never read, disassemble or copy anything from an Adobe installation (binaries, plug-ins, presets,
  procsets, resources, help, fonts, ICC profiles).
- Never copy code or text written by Adobe into this repo, tests included: no procsets
  or PostScript prologs (AGM, CoolType, the Illustrator prologs), no sample files.
  Write the test inputs from scratch, from the public specifications (PostScript Language
  Reference, PDF / ISO 32000, TIFF, EPSF/DCS).
- Behavior comes only from public documentation (helpx, published specs, forum posts), cited
  by URL, and from files that users send and that are theirs (used locally, never committed).
  Never copy Adobe icons, art, presets or text beyond feature names.
- If a task seems to need any of this, stop and say so. `cargo xtask brands` (run by
  `cargo xtask ci`) refuses another vendor's product or company name in what users and
  agents read; `cargo xtask assets` refuses an asset without a line in `ASSETS.md`.
- Never copy GPL/AGPL code (Inkscape, lib2geom…).

### Assets
- Never add, copy, vectorize from, or ship an icon, image, art, cursor, preset,
  swatch/brush/symbol/pattern/style library, ICC profile or screenshot from an Adobe
  product, or from a source whose license does not allow it.
- Every asset is: original work for Local Vector (licensed MIT OR Apache-2.0), OSI
  open source, public domain / CC0, or Creative Commons with redistribution allowed.
- **Every asset file has a line in [`ASSETS.md`](ASSETS.md)** (path, author, source, license,
  notes). License text sits next to the asset (`assets/fonts/OFL-*.txt`) and is summarized in
  `NOTICE`. `cargo xtask assets` (run by `cargo xtask ci`) fails on an asset without attribution.
- Fonts live in [storytold/craft-fonts](https://github.com/storytold/craft-fonts); this fork
  keeps the copy in `assets/craft-fonts/` (committed, so release and CI do not need the network).
  The app uses them only through `CRAFT_FONTS_DIR` (`CRAFT_FONTS_DIR="$PWD/assets/craft-fonts" cargo xtask
  ci`, absolute path), read by `crates/text/build.rs` into `localvector_text::CRAFT_FONTS`; never
  in `Cargo.toml`. Everything builds, tests and runs with an empty `CRAFT_FONTS`. Details:
  `docs/development.md` › Fonts.
- Original code and assets are MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`).
- Prefer code-generated art for patterns (swatches, brushes, symbols, patterns, cursors). If an
  asset's provenance is uncertain, do not add it.

### Never-crash (no panic in shipped code)
A crash loses unsaved work. Files, pasted data, MCP and control channel messages,
and command parameters are untrusted input.
- Fallible work returns `Result` (or `Option`); the caller handles it or propagates with `?`. Failures
  reach the user as an error message (`EngineError` for commands, the crate's own type below the
  engine), never as an abort.
- The workspace lints ban, outside tests: `unwrap()`, `expect()`, `panic!`, `unreachable!`,
  `todo!`, `unimplemented!`. Use `?`, `.ok_or(…)?`, `let … else { return … }`, `if let`,
  `unwrap_or` / `unwrap_or_default` / `unwrap_or_else`, `.first()` / `.last()` / `.split_last()`, and
  a real error in the match arm that "can't happen".
- No implicit panic: `.get(i)` instead of `v[i]` / `&s[a..b]` with an index coming from data; no
  integer division by zero; cap sizes and counts read from input; check that floats are
  finite before casting or iterating.
- Do not silence an error just to quiet the lint: `let _ =` / `.ok()` only where ignoring the failure is the
  right behavior, with a comment saying why.
- Tests may unwrap and panic (`#[test]`, `#[cfg(test)]`, `tests/`, `testkit`).
- `localvector_engine::guard` is the last line of defense: every entry point (commands, tool
  events, MCP requests, the UI frame, control channel requests) catches panics, reverts the
  document and reports an internal error. It is meant for bugs and does not replace `Result`.
- Untrusted input is fuzzed (`engine/tests/import_fuzz.rs`, `engine/tests/command_sweep.rs`,
  `format/tests/prop_format.rs`, `mcp/tests/protocol_props.rs`). Extend these tests when adding an
  importer, parser or protocol method.

### Everything is a command
Visible behavior = a command in `crates/engine/src/cmd/*` (id, label, menu path, shortcut,
parameter docs, `enabled`, `run`) + tests. Tools emit commands (Begin/Preview/Commit).
UI-only commands live in `crates/ui-egui/src/menus.rs` (`UI_COMMANDS`). The control channel and MCP
reach all of them.

### Agent-native (MCP)
Every command is reachable by an agent through the control channel and MCP (`localvector-cli mcp`, see
`docs/mcp.md`). The suite's shared plumbing lives in `libs/craft-libs/crates/mcp` (crate
`craft-mcp`, source in the `local-libs` repo): stdio server JSON-RPC framing, `"$N"` steps of
batch/script, `--automation-read-root`/`--automation-write-root` flags, `--connect PORT` (`remote`) and the control
channel's token (`control_auth`: the gate, the token file, the client's lookup). Use it
instead of writing a new parser; what stays in this app is `crates/mcp` (tools, resources, prompts,
cancellation) and the engine's confinement. `run --script job.json` and `commands --search TEXT` are the
same paths without an MCP client.

### New cursor
The app decides which cursors exist. For a tool state with its own cursor: add the
`Cursor` variant (`crates/tools/src/lib.rs`, with a doc comment), return it from the tool's `cursor()` with a test,
cover it in `cursor_icon` (`crates/ui-egui/src/canvas.rs`), draw it in `crates/ui-egui/src/cursors.rs`
or give it a stand-in in `Cursor::stand_in()`, and add the `[[cursor]]` entry in
`crates/tools/src/cursors.toml` (when it appears, in terms of behavior, and the hotspot; never another
app's visual).

### Layers and UI
- Layers are enforced by `cargo xtask layers`. Nothing below L6 depends on
  egui/eframe/winit/rfd.
- The UI is thin: panels read state from the engine and act through `app.run(id, params)`; colors come from
  `theme::Tokens`.

### Rust only and time
- **Rust only** (no hand-written JS/TS).
- **Time goes through `chrono`** (a workspace dep). Never write UTC/calendar conversion by hand;
  each crate has only its own format string. The exception is range extension: beyond the years that
  chrono represents, shift the date by whole Gregorian cycles of 400 years (146,097 days),
  let chrono compute month and day and add the cycles back.

### Test corpus
Real-file oracles (PSDs made with Photoshop etc.) live in
[`storytold/photocraft-corpus`](https://github.com/storytold/photocraft-corpus). Never commit
large binary fixtures here; fetch them pinned by commit and sha256, as PhotoCraft does with
`cargo xtask corpus`.

### Quality gates
Before every commit: `cargo xtask ci` (fmt, clippy `-D warnings` including the no-panic lints,
tests, doctests, layers, and the `assets`, `brands` and `cursors` gates). One task id per commit (`M2.1: pen tool`).

### Tests never reach the user's computer
`cargo test` must not read, write or show anything of the person at the keyboard.
- What does (the updater, the user's font and template folders, the start marker, the log, `instance.json`) is
  born off or takes its folder as an argument, and only `main` turns it on. `crates/ui-egui/src/system_tests.rs`
  reads the sources and fails when a test could reach it again: extend it with every new service.
- A test's files go in `localvector_testkit::TestDir` (a folder of its own on every call, removed at the end) or, in
  the thread of the test, `own_temp_dir()`; tokens in `TestTokenDir`.
- A test starts the programs with `program()` (`tests/it/main.rs` of each app), which leaves the user's settings and
  variables out. Never start the app without an argument that ends it before the window.

## Running and looking at the app
- The control channel's token file goes when `main` drops the channel (`control_server::Control`). Code that ends the
  process elsewhere while the window runs closes it first (`control_server::Handle`), and never calls
  `std::process::exit` without closing it. Nothing uses `eprintln!` once the channel is open. A process the app starts goes through `control_server::hide_token`.
- `cargo run --release -p localvector -- --control 7979 [file.vectorcraft]`. A port already
  taken stops the app: pick another one.
- Drive it with JSON lines on `127.0.0.1:7979`. The first line of a connection is
  `{"id":0,"method":"auth","params":{"token":"…"}}`, with the token of the file the app names in its log
  (`docs/control-protocol.md`, Authentication); then `{"id":1,"method":"engine.execute","params":…}` and
  `{"id":2,"method":"ui.screenshot","params":{"path":"…"}}`. Methods:
  `crates/ui-egui/src/control.rs`.
- **For UI work, look at the result** (`ui.screenshot`, read the PNG). If the screenshot fails
  (locked screen), check the art with `ui.render` / `localvector-cli run … --export x.png` and cover
  panels with a headless egui frame test.
- MCP: `localvector-cli mcp` (see `docs/mcp.md`). Performance: `localvector-cli perf` and
  `localvector-cli bench FILE`.

### Starting the window: ours, with the suite's `Launch` for OpenGL
`main` answers the OpenGL probe (`craft_platform::graphics::answer_opengl_probe`) as its first statement, before the
token leaves the environment: the probe is this program started again, and it must do nothing else.

The other Local apps open the window with `craft_platform::graphics::Launch`. Here `gpu.rs` does it, on purpose,
because `Launch` would lose: the start marker (`graphics-start.json`) that leaves an adapter out after a crash or a
failure, across starts; the start with OpenGL alone after a crash while the adapters were listed; OpenGL on the
graphics card, not the processor, when the card's Direct3D 12 adapter is the one left out; `WGPU_ADAPTER_NAME`; and the choice by
monitor and by Wayland compositor. When Direct3D 12 lists no graphics card, OpenGL is the first choice, and there `Launch`
opens the window, so that its probe tries the driver in another process first. When this app lists OpenGL itself (an adapter
left out, `WGPU_ADAPTER_NAME`, a crash while listing), `lists_opengl` asks the same probe (`OpenGlProbe::refusal`) and
leaves a refused driver out; an ordinary start asks nothing. Only `WGPU_BACKEND`, a person's own choice, loads OpenGL
untried. After a crash while listing with OpenGL refused, nothing is left: the app says so, ends, and the next start tries
everything again (`Startup::give_up`).

No failure to start ends in silence: `startup_failure.rs` says it on standard error and in the log. On Windows, where
nobody reads standard error and no program drives the app, it says it in a message box too. A refused command line or
control channel (`refuse_start`) opens no log, which would rotate away an open window's; `--control` or
`--control-token` on the command line and `LOCALVECTOR_NO_PREFS` count as a program, a port from
`LOCALVECTOR_CONTROL_PORT` alone doesn't. The box never shows an option's value.

### What closing keeps
- **An update** (`closing.rs`, `holds_open_work`) waits while there is a changed document, a dialog or a file dialog, a
  drag or a preview, text being typed, a button held, input queued by the control channel, or work in the background (save,
  export, print, placement, trace, plug-in). Work that shows no progress for 10 minutes stops counting. Not seen:
  text being typed in a panel that floats in a window of its own, a loaded place cursor and the first point of a dimension.
- **Under the update's card** no key acts on the app. A dialog of the app sends the card away first
  (`updates_ui::step_aside`), and no card comes up over a dialog or a file dialog: it waits for the answer
  (`updates_ui::tick`).
- **The end of the Windows session** (`App::on_session_end`) writes the preferences, with the window's place, and a
  recovery copy of every changed document, also with automatic recovery off. The copies start
  before the preferences, whose folder may hang, unless the recovery folder doesn't answer in 0.2 s: it then comes
  after them, and holds up neither them nor the session. It asks nothing and waits at most 1.5 s at
  each of the two notices (Windows gives about 5 s in all). It loses: text typed and not applied, exports, prints, traces
  and plug-ins under way, documents without a recovery folder or with one that doesn't answer, and a copy too large to be written before Windows ends
  the process (the copy before it stays).
- **Closing a document or the window** by hand (`person_closes`) runs at the end of a pass: the field being typed in takes
  its text first, one in a floating panel's own window too, open menus go away, and an untouched dialog is cancelled. A drag on the canvas or a dialog with something
  changed in it holds the close back, and a sentence over everything says why (`closing/notice.rs`: the status bar is behind
  the backdrop). A minimized window comes back with its question. Work in the background (a save, an export, a print) ends
  first, with the window alive and the same place saying so; if it fails, nothing closes. Then it asks about each changed
  document; a save that fails brings the question back. A command of the control channel closes at once.

### Who hears a key
- `app_menus::document_hears` alone decides whether a key reaches the document. A menu drawn with `egui::Area` needs its
  row in `MENUS`, or a reason for none; a test reads them all.
- `answer_keys.rs` decides which press answers a question: never a repeat, nor the press that opened it. Ask it
  (`take_press`) instead of `key_pressed` for Enter, Space and Escape in a dialog.
- A field keeps its keys, except the shortcuts that close and Ctrl+Tab: it takes its text first
  (`shortcuts/from_field.rs`).
- A shortcut held down runs once; undo, redo, zoom, the arrows and the few others that `shortcuts.rs` names go on repeating.
- Help ▸ Search Commands lists the menus first and leaves out commands that need a parameter or only answer a program
  (`palette::for_programs`).

### Words on the screen
`ui.status` keeps the engine's words, which agents read; `shown_status` (`chrome/status_bar.rs`) turns them into a person's
sentence. `DocState::title` stays in English for the same reason; the screen shows `chrome::shown_title`. Names stored in the
document (layers, artboards) are never translated. Two buttons in one row go through `widgets::flat_button_pair`, which puts one
under the other when a language is too long.

### Undo in text fields
A field that shows another item's text while it keeps the focus calls `widgets::forget_typing`; a list or button that
fills a field calls `widgets::record_pick`. Without the focus, the field notices by itself.

## Roadmap and progress docs
- [`ROADMAP.md`](ROADMAP.md): stage, headline numbers and the queue of what is missing — the single home of the
  app's state. When a task changes a headline number or opens/closes a queue item, update
  it there in the same PR.
- [`docs/architecture.md`](docs/architecture.md): the architecture. The rest of `docs/` are design and
  behavior notes per area (`docs/*.md`).
- Assess by behavior against the public documentation, not by a menu item existing. The notes
  are self-assessed: err on the low side; mark each number as measured or estimated.
- Keep the README's Status section in step with the ROADMAP.

## Contributor credits (About window)
- About ▸ Contributors/Models are compiled into the binary from
  `contributors/contributors.json` (commit statistics; never edit by hand) and
  `contributors/people.toml` (names people chose). See `docs/contributors.md`.
- **Agent working for a contributor:** when preparing a PR, check whether your
  human's GitHub user has `[people.<username>]` in `contributors/people.toml`. If not, ask once whether they
  want to be credited by more than the username. If yes, add **only their entry** (copy the
  template at the top of the file) and include it in the PR. If not, change nothing.
- Never add, edit, guess or copy another person's entry. Never edit
  `contributors.json` by hand.

## CI
- The workflows in `.github/workflows/` belong to this repo: they do not call a shared workflow from another
  organization. Do not touch CI in a feature or fix PR; if CI cannot build/test the
  change, that is a task of its own.


## Upstream and the `C:\Dev\storytold` folder

Mentions of `storytold/*` in code, comments, docs and attributions (NOTICE/ATTRIBUTION) are historical reference and a license obligation. **Nothing** is read from `C:\Dev\storytold` at build, test or release: everything comes from the repo itself (crates.io pinned by the lock + vendored `libs/`/`vendor/` + CI that fetches craft-fonts/craft-i18n from GitHub). That folder exists only as a local reference for the `sync-upstream` skill.
