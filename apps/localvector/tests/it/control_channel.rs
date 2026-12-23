//! What stops `localvector --control` before a window exists: a taken port and a token that can't be
//! used. The window itself is never opened here; a regression that got that far is killed.
//!
//! The binary runs with its user folders and its settings inside a `TestTokenDir`, and without the
//! user's `LOCALVECTOR_*` variables.

use std::net::TcpListener;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use craft_mcp::control_auth::ChannelName;
use craft_mcp::control_auth::testing::TestTokenDir;

const BIN: &str = env!("CARGO_BIN_EXE_localvector");

fn channel() -> ChannelName {
    ChannelName::new("localvector").unwrap()
}

/// Run the app with `args`, which must end it with an error before the window, within 20 s.
fn stops(tmp: &TestTokenDir, env: &[(&str, &str)], args: &[&str]) -> String {
    let mut cmd = Command::new(BIN);
    tmp.isolate(&mut cmd, &channel());
    let mut child = cmd
        .args(args)
        .env_remove("LOCALVECTOR_CONTROL_PORT")
        .env_remove("LOCALVECTOR_AUTOMATION_READ_ROOT")
        .env_remove("LOCALVECTOR_AUTOMATION_WRITE_ROOT")
        .env("LOCALVECTOR_NO_PREFS", "1")
        .env("LOCALVECTOR_CONFIG_DIR", tmp.path().join("config"))
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("{args:?}: still running: it went on towards the window");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let Output { status, stdout, stderr } = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&stderr).into_owned();
    assert_eq!(status.code(), Some(1), "{args:?}: {stderr}");
    assert!(stdout.is_empty(), "{args:?}: {stdout:?}");
    stderr
}

#[test]
fn a_taken_port_stops_the_app_before_the_window() {
    let tmp = TestTokenDir::new("taken").unwrap();
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let stderr = stops(&tmp, &[], &["--control", &port.to_string()]);
    assert!(stderr.contains(&format!("failed to bind 127.0.0.1:{port}")), "{stderr}");
    assert!(!tmp.child_tokens(&channel()).file_for_port(port).exists(), "no token is written for a port it doesn't have");
    // The same for a port from the variable.
    let stderr = stops(&tmp, &[("LOCALVECTOR_CONTROL_PORT", &port.to_string())], &[]);
    assert!(stderr.contains(&format!("failed to bind 127.0.0.1:{port}")), "{stderr}");
}

/// What follows the `=` of an option the app doesn't know may be a mistyped token: only the name is
/// said. (The taken port ends the app before the window.)
#[test]
fn an_unknown_option_is_named_without_its_value() {
    let tmp = TestTokenDir::new("unknown").unwrap();
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port().to_string();
    let chosen = "a-token-the-user-chose-0123456789";
    let stderr = stops(&tmp, &[], &["--control", &port, &format!("--control-tokn={chosen}")]);
    assert!(stderr.contains("`--control-tokn`") && !stderr.contains(chosen), "{stderr}");
    // A refused token in the place of the port.
    let stderr = stops(&tmp, &[], &["--control", "--control-token=bad-value"]);
    assert!(stderr.contains("--control needs a port") && !stderr.contains("bad-value"), "{stderr}");
}

#[test]
fn a_token_that_cannot_be_used_stops_the_app_before_the_window() {
    let tmp = TestTokenDir::new("bad-token").unwrap();
    // Free now: the listener is let go.
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let bad = "bad-value";
    let stderr = stops(&tmp, &[("LOCALVECTOR_CONTROL_TOKEN", bad)], &["--control", &port]);
    assert!(stderr.contains("LOCALVECTOR_CONTROL_TOKEN") && stderr.contains("stays closed") && !stderr.contains(bad), "{stderr}");
    let stderr = stops(&tmp, &[], &["--control", &port, "--control-token", bad]);
    assert!(stderr.contains("--control-token") && !stderr.contains(bad), "{stderr}");
    // A token without a channel to use it.
    let chosen = "a-token-the-user-chose-0123456789";
    let stderr = stops(&tmp, &[], &["--control-token", chosen]);
    assert!(stderr.contains("--control <port>") && !stderr.contains(chosen), "{stderr}");
}
