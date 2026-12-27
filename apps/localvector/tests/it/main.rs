//! Integration tests: one test binary for the crate, one module per area.
// Unwrapping and panicking on failure is fine here, unlike in shipped code (AGENTS.md › Robustness).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

/// The built app, without the preferences, log and folders of whoever runs the tests. Every use gives it
/// arguments that end it before a window.
fn program() -> std::process::Command {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_localvector"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("LOCALVECTOR_") {
            c.env_remove(name);
        }
    }
    let nowhere = std::env::temp_dir().join("no-localvector-settings");
    c.env_remove("RUST_LOG").env("LOCALVECTOR_NO_PREFS", "1").env("LOCALVECTOR_CONFIG_DIR", nowhere);
    c
}

mod automation_args;
mod control_channel;
mod help;
#[cfg(windows)]
mod opengl_probe;
