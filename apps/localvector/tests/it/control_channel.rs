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

fn channel() -> ChannelName {
    ChannelName::new("localvector").unwrap()
}

/// A token as a user would choose one: no output may repeat it.
const CHOSEN: &str = "a-token-the-user-chose-0123456789";

/// The app with `args`, its user folders and settings inside `tmp`.
fn app(tmp: &TestTokenDir, args: &[&str]) -> Command {
    let mut cmd = crate::program();
    tmp.isolate(&mut cmd, &channel());
    cmd.args(args).current_dir(tmp.path()).env("LOCALVECTOR_CONFIG_DIR", tmp.path().join("config"));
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

/// A failure of the app itself, and a command line it doesn't take.
const FAILED: i32 = 1;
const BAD_USAGE: i32 = 2;

/// Run `cmd`, which must end with the exit code `code` before the window; its standard error.
fn fails(cmd: &mut Command, code: i32) -> String {
    let Output { status, stdout, stderr } = ends(cmd);
    let stderr = String::from_utf8_lossy(&stderr).into_owned();
    assert_eq!(status.code(), Some(code), "{stderr}");
    assert!(stdout.is_empty(), "{stdout:?}");
    stderr
}

fn stops(tmp: &TestTokenDir, code: i32, env: &[(&str, &str)], args: &[&str]) -> String {
    fails(app(tmp, args).envs(env.iter().copied()), code)
}

/// [`app`] with preferences, and so with a log to open, beside the log of a window that is open: it stays
/// where it is, and no other one is made.
fn stops_beside_a_window(tmp: &TestTokenDir, code: i32, args: &[&str]) -> String {
    let logs = tmp.path().join("config/logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join("localvector.log"), "the open window's").unwrap();
    let stderr = fails(app(tmp, args).env_remove("LOCALVECTOR_NO_PREFS"), code);
    let found: Vec<_> = std::fs::read_dir(&logs).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(found, ["localvector.log"], "the log of the open window was rotated away");
    assert_eq!(std::fs::read_to_string(logs.join("localvector.log")).unwrap(), "the open window's");
    stderr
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
    let stderr = stops(&tmp, FAILED, &[], &["--control", &port]);
    assert!(stderr.contains(&failed), "{stderr}");
    let file = tmp.child_tokens(&channel()).file_for_port(held.local_addr().unwrap().port());
    assert!(!file.exists(), "no token is written for a port it doesn't have");
    // The same for a port from the variable.
    let stderr = stops(&tmp, FAILED, &[("LOCALVECTOR_CONTROL_PORT", &port)], &[]);
    assert!(stderr.contains(&failed), "{stderr}");
}

#[test]
fn a_refused_channel_is_said_once_and_leaves_the_open_windows_log() {
    let tmp = TestTokenDir::new("once").unwrap();
    let (_held, port) = held_port();
    let failed = format!("failed to bind 127.0.0.1:{port}");
    let stderr = stops_beside_a_window(&tmp, FAILED, &["--control", &port]);
    assert_eq!(stderr.matches(&failed).count(), 1, "{stderr}");
    let stderr = stops_beside_a_window(&tmp, FAILED, &["--control", &port, "--automation-read-root", "missing"]);
    assert_eq!(stderr.matches("cannot open the automation read root").count(), 1, "{stderr}");
}

/// An option the app doesn't know stops it before the channel: a mistyped root would leave the
/// channel unconfined. Only its name is said, in either form: the value may be a token.
#[test]
fn an_unknown_option_stops_the_app_before_the_channel() {
    let (_held, port) = held_port();
    for args in [&[&format!("--control-tokn={CHOSEN}") as &str][..], &["--control-tokn", CHOSEN]] {
        let tmp = TestTokenDir::new("unknown").unwrap();
        let args = [&["--control", &port], args].concat();
        let stderr = stops_beside_a_window(&tmp, BAD_USAGE, &args);
        assert_eq!(stderr, "localvector: unknown option `--control-tokn`\n");
    }
}

/// The same without a channel. What follows the option is not opened, nor handed to a running
/// window: the app doesn't get as far as looking for one.
#[test]
fn an_unknown_option_stops_the_app_without_a_channel() {
    for args in [&[&format!("--control-tokn={CHOSEN}") as &str][..], &["--control-tokn", CHOSEN], &["--what"], &["drawing.svg", "--what"]] {
        let tmp = TestTokenDir::new("unknown-alone").unwrap();
        let stderr = stops_beside_a_window(&tmp, BAD_USAGE, args);
        assert_eq!(stderr.matches("unknown option `--").count(), 1, "{stderr}");
        assert!(!stderr.contains(CHOSEN), "{stderr}");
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
        let stderr = stops(&tmp, BAD_USAGE, &[], &[&["--control", &port], option].concat());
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
    for name in [&["--drawing.svg"][..], &["./--drawing.svg"], &["./--not-there.svg"], &["--", "--not-there.svg", "--help"]] {
        let stderr = stops(&tmp, FAILED, &[], &[&["--control", &port], name].concat());
        assert!(stderr.contains("failed to bind") && !stderr.contains("unknown option"), "{stderr}");
    }
}

#[test]
fn what_stands_in_the_ports_place_is_never_repeated() {
    let tmp = TestTokenDir::new("port").unwrap();
    for args in [&["--control", CHOSEN][..], &[&format!("--control={CHOSEN}")], &["--control", "--control-token=bad-value"]] {
        let stderr = stops(&tmp, BAD_USAGE, &[], args);
        assert_eq!(stderr, "localvector: --control needs a port number from 1 to 65535\n");
    }
    let stderr = stops(&tmp, BAD_USAGE, &[("LOCALVECTOR_CONTROL_PORT", CHOSEN)], &[]);
    assert_eq!(stderr, "localvector: LOCALVECTOR_CONTROL_PORT needs a port number from 1 to 65535\n");
}

#[test]
fn a_token_that_cannot_be_used_stops_the_app_before_the_window() {
    let tmp = TestTokenDir::new("bad-token").unwrap();
    let bad = "bad-value";
    // The channel takes its port before it looks at the variable, so the port has to be free, and nothing
    // keeps another program from taking it first: then the test asks for another one.
    let stderr = (0..20)
        .map(|_| TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string())
        .map(|port| stops(&tmp, FAILED, &[("LOCALVECTOR_CONTROL_TOKEN", bad)], &["--control", &port]))
        .find(|stderr| !stderr.contains("failed to bind"))
        .expect("a free port");
    assert!(stderr.contains("LOCALVECTOR_CONTROL_TOKEN") && stderr.contains("stays closed") && !stderr.contains(bad), "{stderr}");
    // A wrong option is refused before the port matters.
    let (_held, port) = held_port();
    let stderr = stops(&tmp, BAD_USAGE, &[], &["--control", &port, "--control-token", bad]);
    assert!(stderr.contains("--control-token") && !stderr.contains(bad), "{stderr}");
    // A token without a channel to use it.
    let stderr = stops(&tmp, BAD_USAGE, &[], &["--control-token", CHOSEN]);
    assert!(stderr.contains("--control <port>") && !stderr.contains(CHOSEN), "{stderr}");
}

/// "Open with" on a file whose name isn't Unicode: the app used to panic on it.
#[test]
fn a_name_that_is_not_unicode_does_not_end_the_app() {
    #[cfg(windows)]
    let name = {
        use std::os::windows::ffi::OsStringExt as _;
        std::ffi::OsString::from_wide(&[0x61, 0xD800, 0x2E, 0x73, 0x76, 0x67])
    };
    #[cfg(not(windows))]
    let name = {
        use std::os::unix::ffi::OsStringExt as _;
        std::ffi::OsString::from_vec(b"a\xFF.svg".to_vec())
    };
    let tmp = TestTokenDir::new("name").unwrap();
    let (_held, port) = held_port();
    // The taken port ends it, after the arguments were read.
    let stderr = fails(app(&tmp, &["--control", &port]).arg(name), FAILED);
    assert!(stderr.contains("failed to bind") && !stderr.contains("panicked"), "{stderr}");
}
