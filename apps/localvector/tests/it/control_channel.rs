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

/// A token as a user would choose one: no output may repeat it.
const CHOSEN: &str = "a-token-the-user-chose-0123456789";

/// The app with `args`, its user folders and settings inside `tmp`.
fn app(tmp: &TestTokenDir, args: &[&str]) -> Command {
    let mut cmd = Command::new(BIN);
    tmp.isolate(&mut cmd, &channel());
    cmd.args(args)
        .current_dir(tmp.path())
        .env_remove("LOCALVECTOR_CONTROL_PORT")
        .env_remove("LOCALVECTOR_AUTOMATION_READ_ROOT")
        .env_remove("LOCALVECTOR_AUTOMATION_WRITE_ROOT")
        .env_remove("RUST_LOG")
        .env("LOCALVECTOR_NO_PREFS", "1")
        .env("LOCALVECTOR_CONFIG_DIR", tmp.path().join("config"));
    cmd
}

/// Run `cmd`, which must end by itself, before the window, within 20 s.
fn ends(cmd: &mut Command) -> Output {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("still running: it went on towards the window");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().unwrap()
}

/// Run `cmd`, which must end with an error before the window; its standard error.
fn fails(cmd: &mut Command) -> String {
    let Output { status, stdout, stderr } = ends(cmd);
    let stderr = String::from_utf8_lossy(&stderr).into_owned();
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout:?}");
    stderr
}

fn stops(tmp: &TestTokenDir, env: &[(&str, &str)], args: &[&str]) -> String {
    fails(app(tmp, args).envs(env.iter().copied()))
}

/// [`app`] with preferences, and so with a log file, in `tmp`; what the log says at the end.
fn stops_with_log(tmp: &TestTokenDir, args: &[&str]) -> (String, String) {
    let stderr = fails(app(tmp, args).env_remove("LOCALVECTOR_NO_PREFS"));
    (stderr, std::fs::read_to_string(tmp.path().join("config/logs/localvector.log")).unwrap())
}

/// A port of the test's, held so that the app can't open its channel there (and so never gets to
/// the window).
fn held_port() -> (TcpListener, String) {
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port().to_string();
    (held, port)
}

#[test]
fn a_taken_port_stops_the_app_before_the_window() {
    let tmp = TestTokenDir::new("taken").unwrap();
    let (held, port) = held_port();
    let failed = format!("failed to bind 127.0.0.1:{port}");
    let stderr = stops(&tmp, &[], &["--control", &port]);
    assert!(stderr.contains(&failed), "{stderr}");
    let file = tmp.child_tokens(&channel()).file_for_port(held.local_addr().unwrap().port());
    assert!(!file.exists(), "no token is written for a port it doesn't have");
    // The same for a port from the variable.
    let stderr = stops(&tmp, &[("LOCALVECTOR_CONTROL_PORT", &port)], &[]);
    assert!(stderr.contains(&failed), "{stderr}");
}

#[test]
fn a_taken_port_is_said_once_on_standard_error_and_once_in_the_log() {
    let tmp = TestTokenDir::new("once").unwrap();
    let (_held, port) = held_port();
    let failed = format!("failed to bind 127.0.0.1:{port}");
    let (stderr, log) = stops_with_log(&tmp, &["--control", &port]);
    assert_eq!(stderr.matches(&failed).count(), 1, "{stderr}");
    assert_eq!(log.matches(&failed).count(), 1, "{log}");
}

/// An option the app doesn't know stops it before the channel: a mistyped root would leave the
/// channel unconfined. Only its name is said, in either form: the value may be a token.
#[test]
fn an_unknown_option_stops_the_app_before_the_channel() {
    let (_held, port) = held_port();
    for args in [&[&format!("--control-tokn={CHOSEN}") as &str][..], &["--control-tokn", CHOSEN]] {
        let tmp = TestTokenDir::new("unknown").unwrap();
        let args = [&["--control", &port], args].concat();
        let (stderr, log) = stops_with_log(&tmp, &args);
        for said in [&stderr, &log] {
            assert_eq!(said.matches("unknown option `--control-tokn`").count(), 1, "{said}");
            assert!(!said.contains(CHOSEN) && !said.contains("failed to bind"), "{said}");
        }
    }
}

/// The same without a channel. What follows the option is not opened, nor handed to a running
/// window: the app doesn't get as far as looking for one.
#[test]
fn an_unknown_option_stops_the_app_without_a_channel() {
    for args in [&[&format!("--control-tokn={CHOSEN}") as &str][..], &["--control-tokn", CHOSEN], &["--what"], &["drawing.svg", "--what"]] {
        let tmp = TestTokenDir::new("unknown-alone").unwrap();
        let (stderr, log) = stops_with_log(&tmp, args);
        for said in [&stderr, &log] {
            assert_eq!(said.matches("unknown option `--").count(), 1, "{said}");
            assert!(!said.contains(CHOSEN), "{said}");
        }
        assert!(!tmp.path().join("config/instance.json").exists(), "it went on to the running instance");
    }
}

#[test]
fn help_and_version_win_over_an_unknown_option() {
    let tmp = TestTokenDir::new("help").unwrap();
    for (last, says) in [("--help", "Usage: localvector "), ("--version", "localvector ")] {
        let out = ends(&mut app(&tmp, &["--control-tokn", CHOSEN, last]));
        assert!(out.status.success() && out.stderr.is_empty(), "{last}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.starts_with(says) && !stdout.contains(CHOSEN), "{stdout}");
    }
}

/// The token file is the client's option: the app says which are its own.
#[test]
fn the_token_file_option_is_the_clients() {
    let tmp = TestTokenDir::new("token-file").unwrap();
    let (_held, port) = held_port();
    for option in [&["--control-token-file", CHOSEN][..], &[&format!("--control-token-file={CHOSEN}")]] {
        let stderr = stops(&tmp, &[], &[&["--control", &port], option].concat());
        for says in ["--control-token-file", "localvector-cli mcp", "--control-token or LOCALVECTOR_CONTROL_TOKEN"] {
            assert!(stderr.contains(says), "{stderr}");
        }
        assert!(!stderr.contains(CHOSEN), "{stderr}");
    }
}

/// A file that is there is a file, whatever its name. (The taken port ends the app.)
#[test]
fn an_existing_file_named_like_an_option_is_a_file() {
    let tmp = TestTokenDir::new("dashes").unwrap();
    std::fs::write(tmp.path().join("--drawing.svg"), "").unwrap();
    let (_held, port) = held_port();
    for name in ["--drawing.svg", "./--drawing.svg", "./--not-there.svg"] {
        let stderr = stops(&tmp, &[], &["--control", &port, name]);
        assert!(stderr.contains("failed to bind") && !stderr.contains("unknown option"), "{stderr}");
    }
}

#[test]
fn what_stands_in_the_ports_place_is_never_repeated() {
    let tmp = TestTokenDir::new("port").unwrap();
    for args in [&["--control", CHOSEN][..], &[&format!("--control={CHOSEN}")], &["--control", "--control-token=bad-value"]] {
        let stderr = stops(&tmp, &[], args);
        assert_eq!(stderr, "localvector: --control needs a port number from 1 to 65535\n");
    }
    let stderr = stops(&tmp, &[("LOCALVECTOR_CONTROL_PORT", CHOSEN)], &[]);
    assert_eq!(stderr, "localvector: LOCALVECTOR_CONTROL_PORT needs a port number from 1 to 65535\n");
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
    let stderr = stops(&tmp, &[], &["--control-token", CHOSEN]);
    assert!(stderr.contains("--control <port>") && !stderr.contains(CHOSEN), "{stderr}");
}
