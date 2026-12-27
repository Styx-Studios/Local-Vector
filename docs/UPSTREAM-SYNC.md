# Upstream sync

The Local suite's port/rebrand: main is ours, the upstream is a source of candidate changes and
nothing enters without review.

## Base

- Upstream: `storytold/vectorcraft`, commit **683abdb2d** (2026-11-02, merge of #5080). The tree
  started from that commit.
- Proof (checked 2026-11-21 against the shallow clone at `C:\Dev\storytold\vectorcraft`): 5 of the
  7 testable files of `683abdb2d^..683abdb2d` match the upstream; the two remaining are
  `Cargo.toml` and `Cargo.lock`, which are ours.
- Fork: `Styx-Studios/Local-Vector`, own version on the `0.22.x` line.
- Nothing is read from `C:\Dev\storytold` in build, test or release; the folder is only a local
  reference for the `sync-upstream` skill.

## Vendored winprint.rs

`libs/winprint.rs` is `storytold/winprint.rs` at `f084d35`, byte for byte, the same tree as in Local Raster and
Local Sheets (Local PDF has the same content). What came in with it: PDF job by stream (`17f5f1e`, `b334ebb`,
`03a4fb6`, `800a6f9`), page rendered at the job's resolution (`6f3012d`), multi-thread Direct2D factory (`f256775`), XML ticket (`2390a37`, `cbffb07`),
`PrintTicket::from_dev_mode` and `PrinterDevice::is_xps_driver` unused for now (`8ae097e`, `bc06a7c`), the teardown of
the tests' file ports (`f084d35`) and the PDFium download's build-dependencies optional behind the `pdfium` feature
(`6758393`). Left out: the upstream's CI, StepSecurity and Harden-Runner commits (`.github/workflows/` stays at
`c32b8e7` and `675a33c`) and `crates/gdi/Cargo.lock`. The app uses `winprint` with `default-features = false`;
`reqwest`, `sigstore-*` and `aws-lc-sys` are not compiled.

## Vendored craft-print

`libs/craft-libs/crates/print` (`craft-print`, which has no source in `local-libs`) is Local Raster's copy since
2026-12-10, the copy every app that has this crate now carries. Over the earlier copy it brings two
`storytold/craft-libs` fixes: the validated PrintTicket gets the driver's own prefixes for its vendor namespaces back
(`ticket::respell`; `0348d2990`, `766f1c6f2`, `23bd96375`, `5f00550cf`, #307), without which a Brother driver fails
every page with `0x80040003`; and the reason for an empty printer list on Linux and macOS is logged (`733a038aa`, #429,
a new `log` edge on Unix). The crate's public API did not change.

## Control channel: ours past the socket

The upstream's channel has no authentication; ours asks every connection for a token. These files diverge, so a
fix to them is adapted by hand:

- `apps/localvector/src/control_server.rs`: `craft_mcp::control_auth` has the accept loop, the connection limit and
  refusals in place of the upstream's `accept_loop`, `acquire_slot` and `spawn_connection`; the channel opens before the window.
  The line rules, the reply deadline and the tickets are still the upstream's.
- `apps/localvector/src/control_deadlines.rs`: the reader wraps the `BufReader` the gate hands over.
- `apps/localvector/src/main.rs`, `gpu.rs`, `app.rs`: the channel closes on every way out of the process.
- `crates/mcp/src/backend.rs`: `Remote` wraps `craft_mcp::remote::Remote` and its cancellable call.
- `apps/localvector-cli/src/mcp_target.rs` (ours): which app or headless session `mcp` uses.

## Start, command line and closing: ours

Fixes from the upstream to these files are adapted by hand too:

- `apps/localvector/src/gpu.rs`: the upstream's choice of adapter and start marker, plus the suite's `Launch` where only
  OpenGL can draw (`AGENTS.md`, Starting the window) and `startup_failure.rs`, which tells a failure in a window.
- `apps/localvector/src/automation_args.rs`, `apps/localvector-cli/src/fail.rs`: an unknown option ends the program with
  code 2, named without its value, before the log opens; `--` ends the options.
- `apps/localvector/src/single_instance.rs`: both sides prove they read `instance.json` without sending what is in it. The
  file isn't read by versions before this one, nor theirs by it: beside each other each opens its own window.
- `crates/ui-egui/src/closing.rs` and `crates/engine/src/cmd/recovery.rs` (`last_jobs`): what an update waits for and what
  the end of the session writes.

## Vendored craft-update: the suite's permanent fork (outside the sync)

`libs/craft-libs/crates/update` is **out of scope** for this upstream sync. It is our crate, hosted
in the Local suite's `craft-libs`, and a **conscious permanent fork** of the upstream
`craft-update` — unified across the 10 apps on 2026-11-13, with a diff of thousands of lines
against `storytold/craft-libs/crates/update` (MSI context/migrate, launcher pins, `offers_update`,
`desktop_register`, single app catalog). No sync diff fits it.

`craft-platform`, `craft-i18n` and `craft-window` (`libs/craft-libs/crates/platform`, `crates/i18n`, `crates/window`) are ours too since 2026-12-04 and are **out of scope** for the same reason: their source is `Styx-Studios/local-libs`, they change only there and are replicated with `sync.ps1 -Crate <crate> -Mode push`; `scripts/check-mirror.sh` fails on an edited copy.

Bugfix and feature go **straight into the single source** — repo `Styx-Studios/local-libs` (crate
`crates/update`) — and from there are replicated to the apps by the sync script (`sync.ps1 -Mode
push`, ×10 hash guard; the copy vendored here is a mirror). Never edit the local copy directly: the
next sync overwrites it. Upstream contributions only through a **manual Issue/PR**, in English,
when the problem also exists there — the same policy as local-office's `UPSTREAM-CONTRIBUTIONS.md`.
The rest of `craft-libs` follows the normal flow of this document.
