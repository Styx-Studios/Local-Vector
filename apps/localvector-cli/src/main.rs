//! `localvector-cli`: Local Vector from the command line.
//!
//! ```text
//! localvector-cli mcp [--connect 127.0.0.1:7979 [--control-token TOKEN | --control-token-file FILE] | --headless] [--automation-read-root DIR]... [--automation-write-root DIR]...
//! localvector-cli run [--in FILE] [--cmd id [--params '{json}'] | --commands FILE|-]... [--export out.svg]... [--scale 2]
//! localvector-cli commands
//! localvector-cli convert IN OUT [--scale 2] [--artboard 0 | --range 1-3,5] [--outline-text] [--decimals N] [--replace-lossy] [--editing-data] [--preserve-editing] [--ai-version 7|pdf] [--hidden-objects layer|omit|visible] [--transparent-images flatten|omit]
//! localvector-cli info FILE
//! localvector-cli bench FILE [--size 2880x1800] [--iters 5]
//! localvector-cli perf [--paths 50000] [--deep]
//! ```
// Denied, not forbidden: the font listers shared with the desktop app allow it for their
// DirectWrite (Windows) and CoreText (macOS) calls, and `main` for the one `remove_var` at its top;
// nothing else may.
#![deny(unsafe_code)]

use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

/// `println!` / `print!` that end the program quietly when stdout is closed
/// (`localvector-cli commands | head`) instead of panicking with "failed printing to stdout:
/// Broken pipe (os error 32)".
macro_rules! outln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if let Err(e) = writeln!(std::io::stdout(), $($arg)*) {
            $crate::stdout_failed(e);
        }
    }};
}
macro_rules! out {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if let Err(e) = write!(std::io::stdout(), $($arg)*) {
            $crate::stdout_failed(e);
        }
    }};
}

mod fail;
/// The desktop app's CoreText font lister, shared: exports and MCP find the same fonts.
#[cfg(target_os = "macos")]
#[path = "../../localvector/src/mac_fonts.rs"]
mod mac_fonts;
mod mcp_target;
mod perf;
/// The desktop app's settings folder, shared: exports and MCP read the same Fonts folder.
#[path = "../../localvector/src/prefs_dir.rs"]
mod prefs_dir;
/// The desktop app's DirectWrite font lister, shared: exports and MCP find the same fonts.
#[cfg(windows)]
#[path = "../../localvector/src/system_fonts.rs"]
mod system_fonts;
/// The desktop app's affinity-mask reader, shared: renders start workers only for usable cores.
#[cfg(windows)]
#[path = "../../localvector/src/windows_cores.rs"]
mod windows_cores;

use craft_mcp::control_auth::option_name;
use fail::Fail;
use localvector_engine::file_access;
use localvector_mcp::{Backend, Headless, Remote, Server};
use mcp_target::Chosen;
use serde_json::{Value, json};

/// stdout went away. A reader that stopped early (a closed pipe) ends the program quietly, as
/// ripgrep does; any other write error is reported.
fn stdout_failed(e: std::io::Error) -> ! {
    if e.kind() == std::io::ErrorKind::BrokenPipe {
        std::process::exit(0);
    }
    eprintln!("localvector-cli: can't write to stdout: {e}");
    std::process::exit(1);
}

const USAGE: &str = "\
localvector-cli — Local Vector automation

USAGE:
  localvector-cli mcp [--connect ADDR|PORT [--control-token TOKEN | --control-token-file FILE] | --headless] [--automation-read-root DIR]... [--automation-write-root DIR]...
      Run the MCP server on stdio. Default: connect to the app running at 127.0.0.1:7979
      (localvector --control 7979) when the token file it wrote for that port is there, else run a
      headless in-process session (the reason goes to standard error). --connect takes
      ADDR (127.0.0.1:7979) or a bare PORT (7979, which means loopback); a host that isn't loopback
      is refused. The app runs nothing for a client that doesn't send its token first. With
      --connect the token is TOKEN, else the one in FILE, else LOCALVECTOR_CONTROL_TOKEN (which,
      unlike an argument, does not show in the process list), else the one the app wrote for the port to
      control-PORT.token in %USERPROFILE%\\.localvector (Windows), $XDG_RUNTIME_DIR/localvector or
      ~/.cache/localvector: for an app you started as the same user, nothing needs to be given.
      The root flags are the suite's (craft-mcp), so one MCP client configuration works
      in every Craft app: they confine the files the agent's commands read (open, place, relink,
      library loads…) and write (save, export, package, library saves…) to DIR, links followed; each
      may be given more than once, a path inside any of its folders being allowed, and a kind left
      out grants none of its access. They imply --headless: a running app
      enforces its own (localvector --control PORT --automation-read-root DIR …).

  localvector-cli run [--in FILE] [--cmd ID [--params JSON] | --commands FILE|- | --script FILE|-]... [--export FILE]... [--scale N]
      Headless batch: open FILE (any readable format) or start a new document, run commands in
      order, export each FILE in the format its extension picks (see Writable formats; a .ait FILE
      is a template, written as file.saveAsTemplate writes it). --scale sizes raster exports
      (pixels per point, default 1); other formats leave it out. Prints one JSON result per step.
      --commands (or --script, the same thing) reads steps from FILE, or from standard input for -,
      where it stands among the --cmd and --export steps: a JSON array of {\"command\": ID, \"params\":
      {...}} (or \"id\" for \"command\"), or one such object per line (JSON Lines), at most 64 MiB and
      100000 steps. Errors name the step, counting from 0 as \"$N\" references do.

  localvector-cli commands [--search TEXT]
      Print the command catalogue as JSON. --search keeps the commands whose id, label or menu path
      contains TEXT (case-insensitive), as the MCP command_list filter does.

  localvector-cli convert IN OUT [--scale N] [--artboard I | --range R] [--outline-text] [--decimals N] [--replace-lossy] [--editing-data] [--preserve-editing] [--ai-version 7|pdf] [--hidden-objects layer|omit|visible] [--transparent-images flatten|omit]
      Open IN (any readable format) and export OUT in the format its extension picks (see Writable
      formats). --scale sizes a raster OUT (pixels per point, default 1); other formats leave it
      out. --artboard is 0-based, --range 1-based (\"1-3,5\"); a PDF gets every artboard
      unless one of them is given, EPS the bounds of the art, the other formats the first artboard.
      A .ait OUT is a template of every artboard, written as file.saveAsTemplate writes it (not with
      --artboard or --range).
      Live effects are kept, and hidden layers and objects (written hidden in SVG and PSD), with
      SVG's data-* attributes; --outline-text writes SVG text as paths, --decimals sets SVG's coordinate
      precision (1–7, default 3). OUT may not be IN when reading
      IN left things out (hidden text, art or layers it could not read; the notes say which) unless
      --replace-lossy is given. --editing-data opens a .ai or an EPS with editing data from its editing copy
      even where that draws differently from its PDF part or page (which can be older), as long as
      it can be read. A PDF OUT omits the embedded native document unless --preserve-editing is
      given (the app's Save As PDF still defaults to keeping it). With --preserve-editing, when the
      attachment is written the result's warnings say so (it is left out, with its own warning, for
      --artboard or a --range without every artboard).
      The result has the export's warnings, and importWarnings for what reading IN left out.
      --ai-version 7 writes a .ai as the legacy version 7 (layers, groups and type kept; one file
      per artboard, OUT-<artboard>.ai when there are several; default pdf, PDF-compatible), with
      --hidden-objects (default layer: a hidden layer above each layer's hidden objects; omit;
      visible), --transparent-images (default flatten, with the art under them; omit) and
      --outline-text (type as outlines instead of text).

  localvector-cli info FILE
      Print a JSON summary: the import warnings (what didn't come in as it was, such as an EPS
      read from its preview and why), title, colour mode, units, artboards, object counts by
      kind, fonts.

  localvector-cli bench FILE [--size WxH] [--iters N]
      Render FILE (any readable format) fitted to WxH (default 2880x1800) and print ms per frame
      (warm), multithreaded and single-threaded.

  localvector-cli perf [--paths N] [--deep]
      Check the performance budgets (render, pan, hit test, save/load, SVG, Pathfinder, handle
      and segment drags) on a synthetic N-path document (default 50000). Exits non-zero if a
      budget is exceeded, unless the report says the machine is busy. --deep also times work with
      no budget yet and prints memory use (the working set on Windows), with the peak so far on
      Windows and Linux.

A file whose name starts with -- is given after a -- of its own (info -- --name), or as ./--name.
A command line this program doesn't take ends it with exit code 2; any other failure, with 1.
";

/// The usage text plus the formats `document.open` reads and `document.export` writes.
fn usage() -> String {
    use localvector_engine::cmd::fileio::{OPEN_EXTS, export_extensions};
    format!("{USAGE}\nReadable formats: .{}\nWritable formats: .{}\n", OPEN_EXTS.join(", ."), export_extensions().join(", ."))
}

/// Does a subcommand's `args` ask for the usage? `--help` or `-h` counts where an option goes, not as
/// the value of one of the `valued` options before it, so `run --cmd -h` keeps `-h` for `--cmd`. The
/// subcommands check this before they parse or read anything else. After a `--` there are only files.
fn help_requested(args: &[String], valued: &[&str]) -> bool {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--help" | "-h" => return true,
            "--" => return false,
            a if valued.contains(&a) => {
                it.next();
            }
            _ => {}
        }
    }
    false
}

/// Prints the usage, for `help`, `--help` and `-h`.
fn help() -> Result<(), Fail> {
    out!("{}", usage());
    Ok(())
}

fn main() -> ExitCode {
    // The control token's variable leaves the environment first thing, in every mode, so no process
    // this one starts inherits it; `mcp --connect` gets the value.
    let token_variable = match mcp_target::channel_name() {
        Ok(name) => {
            let value = std::env::var_os(name.env_var());
            // SAFETY: this is the first statement of `main`: no thread of this program exists yet and
            // no static of it starts one, so nothing else reads or writes the environment.
            #[allow(unsafe_code, reason = "removing the token's variable before any thread exists")]
            unsafe {
                std::env::remove_var(name.env_var());
            }
            value
        }
        // A constant name, never refused; `mcp` would then stop, saying why.
        Err(_) => None,
    };
    // Before the first render: the cores the process may run on.
    #[cfg(windows)]
    windows_cores::install();
    // Before any font lookup: the fonts font services load (#579).
    #[cfg(windows)]
    system_fonts::install();
    #[cfg(target_os = "macos")]
    mac_fonts::install();
    prefs_dir::install_fonts();
    let args = match arguments(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(e) => return stopped(&e),
    };
    let r = match args.first().map(String::as_str) {
        // `commands` and `info` take no options but `--search`, so `--help` or `-h` anywhere after
        // them prints the usage. The other subcommands check for it themselves.
        Some("commands" | "info") if help_requested(&args[1..], &["--search"]) => help(),
        Some("mcp") => mcp(&args[1..], token_variable),
        Some("run") => run(&args[1..]),
        Some("commands") => commands(&args[1..]),
        Some("convert") => convert(&args[1..]),
        Some("info") => info(&args[1..]),
        Some("bench") => bench(&args[1..]),
        Some("perf") => perf::run(&args[1..]),
        Some("-h" | "--help" | "help") | None => help(),
        Some("-V" | "--version") => {
            outln!("localvector-cli {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(other) => Err(Fail::usage(format!("unknown subcommand `{}`\n\n{}", option_name(other), usage()))),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => stopped(&e),
    }
}

fn stopped(why: &Fail) -> ExitCode {
    eprintln!("localvector-cli: {why}");
    ExitCode::from(why.exit_code())
}

/// The arguments as text. One that isn't Unicode is an error that says where it stands (`std::env::args`
/// panics on it): the commands take their files as text, so there is no way to name that one.
fn arguments(args: impl Iterator<Item = OsString>) -> Result<Vec<String>, Fail> {
    args.enumerate().map(|(i, a)| a.into_string().map_err(|_| Fail::usage(format!("argument {} isn't valid Unicode", i + 1)))).collect()
}

/// A headless session that remembers what the user keeps between runs: the PDF presets saved, the
/// ICC profiles loaded and the plug-ins installed (#2168, #2174, #2541), in the folders next to the preferences that the desktop
/// app uses too. `LOCALVECTOR_NO_PREFS` and `LOCALVECTOR_CONFIG_DIR` apply as they do there.
fn with_stores(mut h: Headless) -> Headless {
    prefs_dir::attach_profile_store(&mut h.session);
    prefs_dir::attach_plugin_store(&mut h.session);
    prefs_dir::attach_pdf_preset_store(&mut h.session);
    h
}

/// The error for an argument that `what` (a subcommand) doesn't take: its name alone (the suite's
/// [`option_name`]), since what comes with it may be a secret, such as a `--control-token=…` given to a
/// subcommand that doesn't take it.
fn unknown_option(what: &str, arg: &str) -> Fail {
    Fail::usage(format!("unknown {what} option `{}`", option_name(arg)))
}

fn mcp(args: &[String], token_variable: Option<OsString>) -> Result<(), Fail> {
    if help_requested(args, &["--connect", "--control-token", "--control-token-file", "--automation-read-root", "--automation-write-root"]) {
        return help();
    }
    // Standard output is the client's JSON-RPC channel: whatever goes wrong here is `main`'s to
    // print on standard error.
    let chosen = mcp_target::choose(args, |name, connect, tokens| craft_mcp::remote::reach_app_with_variable(name, connect, tokens, token_variable))?;
    let backend: Box<dyn Backend> = match chosen {
        Chosen::Confined(roots) => {
            // Every thread of this process, not only the server's: nothing reaches past the roots.
            file_access::confine_process(roots.clone());
            eprintln!("localvector-cli: files confined: {}", roots.describe());
            Box::new(Headless::with_document().with_automation_roots(Some(roots)))
        }
        Chosen::Headless { why } => {
            if let Some(why) = why {
                eprintln!("localvector-cli: headless ({why})");
            }
            Box::new(with_stores(Headless::with_document()))
        }
        Chosen::App(app) => Box::new(Remote::new(app)),
    };
    eprintln!("localvector-cli: MCP server on stdio ({})", backend.describe());
    // The binary owns the logger, not the library: installing one here keeps an embedder that
    // uses `localvector_mcp` free to bring its own. Silent until a client sends logging/setLevel.
    localvector_mcp::logging::install();
    let stdin = std::io::stdin();
    // The server reads and writes from threads of its own, so it takes the handles, not locks held here.
    Server::new(backend).serve(std::io::BufReader::new(stdin), std::io::stdout()).map_err(|e| e.to_string().into())
}

fn commands(args: &[String]) -> Result<(), Fail> {
    if help_requested(args, &["--search"]) {
        return help();
    }
    let mut search: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--search" => search = Some(it.next().ok_or_else(|| Fail::usage("--search needs text"))?.clone()),
            other => return Err(unknown_option("commands", other)),
        }
    }
    let mut h = Headless::new();
    let v = h.call("engine.commands", json!({}))?;
    // `--search` narrows the catalogue by id, label or menu path, as the MCP `command_list`
    // filter does; the shape stays the array `commands` prints, so scripts can pipe it.
    let v = match search {
        None => v,
        Some(needle) => {
            let needle = needle.to_lowercase();
            let hit = |s: &str| s.to_lowercase().contains(&needle);
            let kept: Vec<Value> = v
                .as_array()
                .map(|all| {
                    all.iter()
                        .filter(|c| {
                            ["id", "label"].iter().any(|k| c.get(*k).and_then(Value::as_str).is_some_and(hit))
                                || c.get("menu").and_then(Value::as_array).is_some_and(|m| m.iter().filter_map(Value::as_str).any(hit))
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            Value::Array(kept)
        }
    };
    outln!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    Ok(())
}

fn convert(args: &[String]) -> Result<(), Fail> {
    let valued = ["--scale", "-s", "--artboard", "-a", "--range", "-r", "--decimals", "--ai-version", "--hidden-objects", "--transparent-images"];
    if help_requested(args, &valued) {
        return help();
    }
    let mut files = vec![];
    let (mut scale, mut artboard, mut range, mut outline_text, mut replace_lossy, mut editing_data, mut preserve_editing) =
        (1.0f64, None::<u64>, None::<String>, false, false, false, false);
    let mut decimals = None::<u64>;
    // Legacy `.ai` options, passed on as the export's own.
    let mut legacy: Vec<(&str, String)> = vec![];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--" => files.extend(it.by_ref().cloned()),
            "--scale" | "-s" => scale = it.next().and_then(|v| v.parse().ok()).ok_or_else(|| Fail::usage("--scale needs a number"))?,
            "--artboard" | "-a" => artboard = Some(it.next().and_then(|v| v.parse().ok()).ok_or_else(|| Fail::usage("--artboard needs an index"))?),
            "--range" | "-r" => {
                let named = |r: &&String| r.trim().eq_ignore_ascii_case("all") || localvector_doc::range::is_range(r);
                range = Some(it.next().filter(named).cloned().ok_or_else(|| Fail::usage("--range needs artboards such as 1-3,5"))?);
            }
            "--outline-text" => outline_text = true,
            "--decimals" => {
                let places = it.next().and_then(|v| v.parse::<u64>().ok()).filter(|n| (1..=7).contains(n));
                decimals = Some(places.ok_or_else(|| Fail::usage("--decimals needs a number from 1 to 7"))?);
            }
            "--replace-lossy" => replace_lossy = true,
            "--editing-data" => editing_data = true,
            "--preserve-editing" => preserve_editing = true,
            "--ai-version" => legacy.push(legacy_ai_option("aiVersion", it.next(), "--ai-version needs 7 or pdf")?),
            "--hidden-objects" => legacy.push(legacy_ai_option("hiddenObjects", it.next(), "--hidden-objects needs layer, omit or visible")?),
            "--transparent-images" => legacy.push(legacy_ai_option("transparentImages", it.next(), "--transparent-images needs flatten or omit")?),
            f if f.starts_with("--") => return Err(unknown_option("convert", f)),
            f => files.push(f.to_string()),
        }
    }
    let [input, output] = <[String; 2]>::try_from(files).map_err(|_| Fail::usage("convert needs IN and OUT"))?;
    let template = is_template(&output);
    if template && (artboard.is_some() || range.is_some()) {
        return Err(Fail::usage("a .ait template holds every artboard: --artboard and --range don't apply"));
    }
    if template && legacy.iter().any(|(option, value)| *option == "aiVersion" && value.trim() == "7") {
        return Err(Fail::usage("a .ait template is always PDF-compatible: --ai-version 7 doesn't apply"));
    }
    let mut h = Headless::new();
    let opened = if editing_data {
        let params = json!({"path": input, "editingData": "always"});
        h.call("engine.execute", json!({"command": "document.open", "params": params})).map_err(|e| format!("open {input}: {e}"))?
    } else {
        h.call("app.open", json!({"path": input})).map_err(|e| format!("open {input}: {e}"))?
    };
    let (command, mut params) = if template {
        // Save as Template writes every artboard, with the .ai options.
        ("file.saveAsTemplate", json!({"path": output, "format": "ait", "outlineText": outline_text, "acknowledgeLoss": replace_lossy}))
    } else {
        // A conversion keeps hidden layers and objects, written hidden, where the format can (SVG,
        // PSD).
        let params = json!({"path": output, "artboard": artboard, "range": range, "outlineText": outline_text, "hiddenLayers": true, "acknowledgeLoss": replace_lossy});
        let mut params = with_pixel_scale(params, &output, scale);
        if let Some(decimals) = decimals {
            params["decimals"] = json!(decimals);
        }
        if localvector_engine::cmd::fileio::format_for_name(&output).is_some_and(|f| f.id == "pdf") {
            params["preserveEditing"] = json!(preserve_editing);
        }
        ("document.export", params)
    };
    for (key, value) in legacy {
        params[key] = json!(value);
    }
    let mut r = h.call("engine.execute", json!({"command": command, "params": params})).map_err(|e| format!("export {output}: {e}"))?;
    // What reading the input left out (a missing linked file, an unsupported filter…) matters as
    // much as what writing the output did.
    if let (Some(w), Some(out)) = (opened.get("warnings").filter(|w| w.as_array().is_some_and(|a| !a.is_empty())), r.as_object_mut()) {
        out.insert("importWarnings".into(), w.clone());
    }
    if preserve_editing
        && localvector_engine::cmd::fileio::format_for_name(&output).is_some_and(|f| f.id == "pdf")
        && let Some(obj) = r.as_object_mut()
    {
        // The export leaves the attachment out (with this warning) for --artboard or a --range
        // without every artboard; otherwise it writes it. Read that from the result, not the file.
        let skipped = localvector_engine::cmd::fileio::pdf::EDITING_NEEDS_EVERY_ARTBOARD;
        let embedded = !obj.get("warnings").and_then(Value::as_array).is_some_and(|w| w.iter().any(|w| w.as_str() == Some(skipped)));
        if embedded {
            let note = "The PDF embeds the native Local Vector document as an attachment (preserveEditing).";
            if let Some(Value::Array(w)) = obj.get_mut("warnings") {
                if !w.iter().any(|w| w.as_str() == Some(note)) {
                    w.push(json!(note));
                }
            } else {
                obj.insert("warnings".into(), json!([note]));
            }
        }
    }
    outln!("{r}");
    Ok(())
}

/// The export's `option` with the `value` the command line gives it; `needs` is the error without one that the
/// engine takes.
fn legacy_ai_option<'a>(option: &'a str, value: Option<&String>, needs: &str) -> Result<(&'a str, String), Fail> {
    let value = value.filter(|v| localvector_engine::cmd::fileio::takes_legacy_ai_option(option, v));
    value.map(|v| (option, v.clone())).ok_or_else(|| Fail::usage(needs))
}

/// Is `path` a `.ait` template? `file.saveAsTemplate` writes it; exports don't.
fn is_template(path: &str) -> bool {
    localvector_engine::cmd::fileio::format_for_name(path).is_some_and(|f| f.id == "ait")
}

/// The export `params` for `path`, with `--scale` (pixels per point) when its format is raster.
/// DXF has a `scale` of its own (drawing units per unit), which would resize the drawing and leave
/// its units unset.
fn with_pixel_scale(mut params: Value, path: &str, scale: f64) -> Value {
    if localvector_engine::cmd::fileio::writable_format(None, Some(path)).is_ok_and(|f| f.raster) {
        params["scale"] = json!(scale);
    }
    params
}

fn info(args: &[String]) -> Result<(), Fail> {
    let file = match args {
        [dashes, file, ..] if dashes == "--" => file,
        [option, ..] if option.starts_with("--") && option != "--" => return Err(unknown_option("info", option)),
        [file, ..] if file != "--" => file,
        _ => return Err(Fail::usage("info needs a FILE")),
    };
    let mut h = Headless::new();
    let opened = h.call("app.open", json!({"path": file})).map_err(|e| format!("open {file}: {e}"))?;
    let base = h.call("engine.execute", json!({"command": "file.info", "params": {}}))?;
    let doc = h.session.doc().map_err(|e| e.to_string())?.doc.clone();
    let mut kinds: std::collections::BTreeMap<&'static str, usize> = Default::default();
    doc.walk(|n| *kinds.entry(n.kind_label()).or_default() += 1);
    let fonts = h.call("engine.execute", json!({"command": "text.fonts", "params": {}})).unwrap_or(Value::Null);
    let artboards: Vec<Value> =
        doc.artboards.iter().map(|a| json!({"name": a.name, "rect": [a.rect.x0, a.rect.y0, a.rect.width(), a.rect.height()]})).collect();
    // What didn't come in as it was (an EPS read from its preview says why).
    let v = json!({"file": file, "warnings": opened["warnings"], "info": base, "artboards": artboards, "kinds": kinds, "fonts": fonts});
    outln!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    Ok(())
}

enum Step {
    Cmd(String, Value),
    Export(String),
}

/// The text of a `--commands` / `--script` source: the file `source`, or standard input for `-`,
/// refused past the suite's limit. `flag` names the option in errors (`--commands` or `--script`).
fn read_commands(flag: &str, source: &str) -> Result<String, String> {
    craft_mcp::script::read_source(source, craft_mcp::script::MAX_SOURCE_BYTES).map_err(|e| format!("{flag} {e}"))
}

/// The steps of `--commands source` from its `text`: a JSON array of `{"command": ID, "params":
/// {…}}` objects (`"id"` may stand for `"command"`, as in MCP's `command_batch`), or one such object
/// per line (JSON Lines, blank lines skipped). `first` is the run's index of the first of them
/// (the `N` of `"$N"`), which an error names with the entry's place in the text.
fn parse_commands(flag: &str, source: &str, text: &str, first: usize) -> Result<Vec<Step>, String> {
    let label = format!("{flag} {source}");
    let steps = craft_mcp::script::parse_commands(&label, text, first)?;
    Ok(steps.into_iter().map(|c| Step::Cmd(c.id, c.params)).collect())
}

fn run(args: &[String]) -> Result<(), Fail> {
    let valued = ["--in", "-i", "--cmd", "-c", "--params", "-p", "--commands", "--script", "--export", "-o", "--scale", "-s"];
    if help_requested(args, &valued) {
        return help();
    }
    let mut input: Option<String> = None;
    let mut steps: Vec<Step> = vec![];
    // The step of the `--cmd` just given, which a `--params` sets.
    let mut params_for: Option<usize> = None;
    let mut stdin_read = false;
    let mut scale = 1.0;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |what: &str| it.next().cloned().ok_or_else(|| Fail::usage(format!("{a} needs {what}")));
        match a.as_str() {
            "--in" | "-i" => input = Some(val("a file")?),
            "--cmd" | "-c" => {
                steps.push(Step::Cmd(val("a command id")?, json!({})));
                params_for = Some(steps.len() - 1);
            }
            "--params" | "-p" => {
                let raw = val("JSON")?;
                let p: Value = serde_json::from_str(&raw).map_err(|e| Fail::usage(format!("--params isn't JSON: {e}")))?;
                if !p.is_object() {
                    return Err(Fail::usage("--params must be a JSON object"));
                }
                match params_for.and_then(|i| steps.get_mut(i)) {
                    Some(Step::Cmd(_, params)) => *params = p,
                    _ => return Err(Fail::usage("--params must follow a --cmd")),
                }
            }
            "--commands" | "--script" => {
                let flag = a.clone();
                let source = val("a file, or - for standard input")?;
                if source == "-" && std::mem::replace(&mut stdin_read, true) {
                    return Err(Fail::usage(format!("{flag} - is given twice: standard input is read once")));
                }
                let text = read_commands(&flag, &source)?;
                let read = parse_commands(&flag, &source, &text, steps.len())?;
                steps.extend(read);
                params_for = None;
            }
            "--export" | "-o" => {
                steps.push(Step::Export(val("a file")?));
                params_for = None;
            }
            "--scale" | "-s" => {
                let raw = val("a number")?;
                scale = raw.parse::<f64>().map_err(|_| Fail::usage("--scale needs a number"))?;
            }
            other => return Err(unknown_option("run", other)),
        }
    }

    let mut h = with_stores(Headless::new());
    let mut out = std::io::stdout().lock();
    // A reader that stopped early (a closed pipe) isn't an error, and the batch goes on: its later
    // steps (an export…) still run, unprinted.
    let mut closed = false;
    let mut emit = |v: Value| {
        if closed {
            return Ok(());
        }
        match writeln!(out, "{v}") {
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {
                closed = true;
                Ok(())
            }
            r => r.map_err(|e| e.to_string()),
        }
    };
    if let Some(path) = &input {
        let r = h.call("app.open", json!({"path": path})).map_err(|e| format!("open {path}: {e}"))?;
        emit(json!({"step": "open", "path": path, "result": r}))?;
    } else if !matches!(steps.first(), Some(Step::Cmd(id, _)) if id == "file.new") {
        h.ensure_document();
    }
    // Each step's result, for later steps to refer to (`"$1.id"`, see `localvector_engine::steps`).
    let mut results = vec![];
    for step in steps {
        // The step's index, as `"$N"` names its result.
        let n = results.len();
        let r = match step {
            Step::Cmd(id, params) => {
                let params = localvector_engine::steps::resolve(&params, &results).map_err(|e| format!("step {n} ({id}): {e}"))?;
                let r = h.call("engine.execute", json!({"command": id, "params": params})).map_err(|e| format!("step {n} ({id}): {e}"))?;
                emit(json!({"step": "cmd", "command": id, "result": r}))?;
                r
            }
            Step::Export(path) => {
                let r = if is_template(&path) {
                    h.call("engine.execute", json!({"command": "file.saveAsTemplate", "params": {"path": path, "format": "ait"}}))
                } else {
                    h.call("app.export", with_pixel_scale(json!({"path": path}), &path, scale))
                };
                let r = r.map_err(|e| format!("step {n}: export {path}: {e}"))?;
                emit(json!({"step": "export", "result": r}))?;
                r
            }
        };
        results.push(r);
    }
    Ok(())
}

fn bench(args: &[String]) -> Result<(), Fail> {
    if help_requested(args, &["--size", "--iters"]) {
        return help();
    }
    let mut file = None;
    let (mut w, mut h, mut iters) = (2880u32, 1800u32, 5u32);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--size" => {
                let v = it.next().ok_or_else(|| Fail::usage("--size needs WxH"))?;
                let (a, b) = v.split_once('x').ok_or_else(|| Fail::usage("--size needs WxH"))?;
                w = a.parse().map_err(|_| Fail::usage("bad width"))?;
                h = b.parse().map_err(|_| Fail::usage("bad height"))?;
            }
            "--iters" => iters = it.next().and_then(|v| v.parse().ok()).ok_or_else(|| Fail::usage("--iters needs a number"))?,
            "--" if file.is_none() => file = it.next().cloned(),
            f if file.is_none() && !f.starts_with("--") => file = Some(f.to_string()),
            other => return Err(unknown_option("bench", other)),
        }
    }
    let file = file.ok_or_else(|| Fail::usage("bench needs a FILE"))?;
    let mut hl = Headless::new();
    hl.call("app.open", json!({ "path": file })).map_err(|e| format!("open {file}: {e}"))?;
    let doc = hl.session.doc().map_err(|e| e.to_string())?.doc.clone();
    let b = doc.artboards.first().map(|a| a.rect).ok_or("document has no artboard")?;
    let z = (w as f64 / b.width()).min(h as f64 / b.height()) * 0.95;
    let view = localvector_geom::Affine::translate((w as f64 / 2.0, h as f64 / 2.0))
        * localvector_geom::Affine::scale(z)
        * localvector_geom::Affine::translate(-b.center().to_vec2());
    let opts = localvector_render::RenderOptions::default();
    outln!("{file}: {} nodes, {w}x{h}", doc.layers.iter().map(|l| l.count()).sum::<usize>());
    for threads in [localvector_render::default_threads(), 0] {
        let mut r = localvector_render::Renderer::new();
        r.threads = threads;
        r.render(&doc, w, h, view, &opts);
        let t = std::time::Instant::now();
        for _ in 0..iters {
            r.render(&doc, w, h, view, &opts);
        }
        outln!(
            "  threads {threads}: {:.1} ms/frame (drawn {}, culled {})",
            t.elapsed().as_secs_f64() * 1000.0 / iters as f64,
            r.stats.drawn,
            r.stats.culled
        );
    }
    Ok(())
}
