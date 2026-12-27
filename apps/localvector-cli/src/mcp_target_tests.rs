//! `mcp`'s choice of target, through the suite's `reach_app` over a `TestTokenDir`: a user whose
//! folders are inside a temporary folder and a free port of the test's as the default port. No test
//! reads the user's profile, `LOCALVECTOR_CONTROL_TOKEN` or port 7979. The desktop app's own server is
//! tested in its crate; here the app is a gate that answers each request with its method.

use std::io::{BufRead, Write};
use std::net::TcpListener;
use std::time::Duration;

use craft_mcp::control_auth::testing::TestTokenDir;
use craft_mcp::control_auth::{AcceptLoop, AuthLimits, Gate, Token};
use serde_json::{Value, json};

use super::*;

const CHOSEN: &str = "a-token-the-user-chose-0123456789";
const HINT: &str = "start the app with `localvector --control <port>`";

fn name() -> ChannelName {
    channel_name().unwrap()
}

/// `mcp args`, deciding as a user of `tmp` with `default` as the suite's default address.
fn choose_in(tmp: &TestTokenDir, default: &str, args: &[&str]) -> Result<Chosen, String> {
    choose_or_fail(tmp, default, args).map_err(|e| e.to_string())
}

fn choose_or_fail(tmp: &TestTokenDir, default: &str, args: &[&str]) -> Result<Chosen, Fail> {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    choose(&args, |name, connect, tokens| tmp.reach_app(name, connect, tokens, default, None))
}

fn limits() -> AuthLimits {
    AuthLimits { timeout: Duration::from_secs(2), refused_grace: Duration::from_millis(50), max_authenticated: 1, ..AuthLimits::default() }
}

/// An app on `listener` that asks for `token`.
fn app(listener: TcpListener, token: Token) -> AcceptLoop {
    Gate::with_limits(token, limits())
        .spawn(listener, |mut reader, mut writer| {
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                let msg: Value = serde_json::from_str(&line).unwrap();
                if writeln!(writer, "{}", json!({"id": msg["id"], "ok": true, "result": msg["method"]})).is_err() {
                    return;
                }
                line.clear();
            }
        })
        .unwrap()
}

/// [`app`] on a free port, its token generated where an app of `tmp`'s user writes it; and the port.
fn running_app(tmp: &TestTokenDir) -> (AcceptLoop, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = Token::generate().unwrap();
    tmp.child_tokens(&name()).write_for(&listener, &token).unwrap();
    (app(listener, token), port)
}

/// A port that nothing answers on, and whether anything dialed it.
struct Silent(TcpListener);

impl Silent {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        Self(listener)
    }
    fn port(&self) -> String {
        self.0.local_addr().unwrap().port().to_string()
    }
    fn addr(&self) -> String {
        format!("127.0.0.1:{}", self.port())
    }
    fn dialed(&self) -> bool {
        self.0.accept().is_ok()
    }
}

fn expect_app(chosen: Chosen, port: u16) {
    let Chosen::App(mut remote) = chosen else { panic!("not the app: {chosen:?}") };
    assert_eq!(remote.addr(), format!("127.0.0.1:{port}"));
    assert_eq!(remote.call("document.inspect", json!({})), Ok(json!("document.inspect")));
}

#[test]
fn connect_finds_the_token_of_the_app_by_itself() {
    let tmp = TestTokenDir::new("cli-connect").unwrap();
    let (_app, port) = running_app(&tmp);
    let unused = Silent::new();
    expect_app(choose_in(&tmp, &unused.addr(), &["--connect", &port.to_string()]).unwrap(), port);
    assert!(!unused.dialed(), "the default port is not touched with --connect");
}

#[test]
fn without_connect_the_default_port_with_its_file_is_the_app() {
    let tmp = TestTokenDir::new("cli-default").unwrap();
    let (_app, port) = running_app(&tmp);
    expect_app(choose_in(&tmp, &format!("127.0.0.1:{port}"), &[]).unwrap(), port);
}

#[test]
fn without_connect_and_without_a_file_nothing_is_dialed() {
    let tmp = TestTokenDir::new("cli-nofile").unwrap();
    let default = Silent::new();
    let Chosen::Headless { why: Some(why) } = choose_in(&tmp, &default.addr(), &[]).unwrap() else { panic!("not headless") };
    assert!(why.contains("no control token file") && why.contains("nothing was dialed"), "{why}");
    assert!(!default.dialed());
}

/// The file is there, but whoever holds the port has another token: a leftover of an earlier run.
#[test]
fn without_connect_a_leftover_file_is_headless_and_says_so() {
    let tmp = TestTokenDir::new("cli-stale").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let file = tmp.child_tokens(&name()).write_for(&listener, &Token::generate().unwrap()).unwrap();
    let _app = app(listener, Token::generate().unwrap());
    let Chosen::Headless { why: Some(why) } = choose_in(&tmp, &addr, &[]).unwrap() else { panic!("not headless") };
    assert!(why.contains(&file.display().to_string()) && why.contains("refused"), "{why}");
}

#[test]
fn headless_and_the_automation_roots_dial_nothing() {
    let tmp = TestTokenDir::new("cli-headless").unwrap();
    let default = Silent::new();
    let root = tmp.path().to_string_lossy().into_owned();
    assert!(matches!(choose_in(&tmp, &default.addr(), &["--headless"]), Ok(Chosen::Headless { why: None })));
    assert!(matches!(choose_in(&tmp, &default.addr(), &["--automation-read-root", &root]), Ok(Chosen::Confined(_))));
    assert!(!default.dialed());
}

#[test]
fn the_token_flags_of_mcp_are_strict() {
    let tmp = TestTokenDir::new("cli-flags").unwrap();
    let unused = Silent::new();
    let port = unused.port();
    let root = tmp.path().to_string_lossy().into_owned();
    let err = |args: &[&str]| {
        let refused = choose_or_fail(&tmp, &unused.addr(), args).err().unwrap_or_else(|| panic!("{args:?} must be refused"));
        assert_eq!(refused.exit_code(), 2, "{args:?}: the command line is wrong");
        refused.to_string()
    };
    for (args, says) in [
        (&["--connect", &port, "--control-token", CHOSEN, "--control-token-file", "t"][..], "either"),
        (&["--connect", &port, "--control-token-file"], "needs a file"),
        (&["--connect", &port, "--control-token", "short"], "at least 16 bytes"),
        (&["--connect", &port, "--headless"], "either --connect or --headless"),
        (&["--headless", "--control-token", CHOSEN], "--connect"),
        (&["--automation-read-root", &root, "--control-token-file", "t"], "--connect"),
        (&["--control-token", CHOSEN], "need --connect PORT"),
        (&["--connect", "192.168.1.5:7979"], "loopback only"),
    ] {
        let e = err(args);
        assert!(e.contains(says), "{args:?}: {e}");
        assert!(!e.contains(CHOSEN) && !e.contains("short"), "the token is never repeated: {e}");
    }
    assert!(!unused.dialed());
}

/// The hint to start the app is for the one case where nothing listens at the port given; a live app
/// that refuses, is busy, or whose token isn't found gets the reason alone.
#[test]
fn start_the_app_is_said_only_when_nothing_listens() {
    let tmp = TestTokenDir::new("cli-hint").unwrap();
    let unused = Silent::new();
    let err = |args: &[&str]| choose_in(&tmp, &unused.addr(), args).err().unwrap_or_else(|| panic!("{args:?} must fail"));

    let closed = Silent::new().port();
    let failed = choose_or_fail(&tmp, &unused.addr(), &["--connect", &closed, "--control-token", CHOSEN]).unwrap_err();
    assert_eq!(failed.exit_code(), 1, "the command line is right: {failed}");
    let nobody = err(&["--connect", &closed, "--control-token", CHOSEN]);
    assert!(nobody.starts_with(&format!("cannot connect to 127.0.0.1:{closed}: ")) && nobody.contains(HINT), "{nobody}");

    // An app whose token the user chose: there is no file.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let _app = app(listener, Token::parse(CHOSEN).unwrap());
    let no_token = err(&["--connect", &port]);
    assert!(no_token.contains("no control token") && !no_token.contains(HINT), "{no_token}");
    let wrong = err(&["--connect", &port, "--control-token", "not-the-token-of-this-run-0123456789"]);
    assert!(wrong.contains("refused") && !wrong.contains(HINT), "{wrong}");
    // Its one place is taken.
    let held = choose_in(&tmp, &unused.addr(), &["--connect", &port, "--control-token", CHOSEN]).unwrap();
    let busy = err(&["--connect", &port, "--control-token", CHOSEN]);
    assert!(busy.contains("busy") && !busy.contains(HINT), "{busy}");
    drop(held);
    assert!(!unused.dialed());
}
