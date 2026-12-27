//! Integration tests: one test binary for the crate, one module per area.
// Unwrapping and panicking on failure is fine here, unlike in shipped code (AGENTS.md › Robustness).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

/// The built `localvector-cli`, kept out of the settings folder of whoever runs the tests: the fonts,
/// profiles, plug-ins and presets there, and the control tokens. A test of what it keeps between runs
/// names a folder of its own.
fn program() -> std::process::Command {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_localvector-cli"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("LOCALVECTOR_") {
            c.env_remove(name);
        }
    }
    let nowhere = std::env::temp_dir().join("no-localvector-settings");
    c.env("LOCALVECTOR_NO_PREFS", "1").env("LOCALVECTOR_CONFIG_DIR", nowhere);
    c
}

mod cli;
mod fileio;
mod mcp_connect;
mod mcp_e2e;
