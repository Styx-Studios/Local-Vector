//! `localvector-cli mcp --connect` against an app behind the suite's gate, with the built binary: where
//! the token comes from, and that a failure says so on standard error and nothing on standard output,
//! the MCP client's channel.
//!
//! Every child runs with its user folders inside a `TestTokenDir`, without `LOCALVECTOR_CONTROL_TOKEN`,
//! and with `--connect` to a free port: nothing reads the user's profile or port 7979.

use std::io::{BufRead, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use craft_mcp::control_auth::testing::TestTokenDir;
use craft_mcp::control_auth::{AcceptLoop, AuthLimits, ChannelName, Gate, Token};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_localvector-cli");
const CHOSEN: &str = "a-token-the-user-chose-0123456789";

fn channel() -> ChannelName {
    ChannelName::new("localvector").unwrap()
}

/// An app that answers every authenticated request with its method, and notes the methods.
struct StandIn {
    port: String,
    methods: Arc<Mutex<Vec<String>>>,
    _accepting: AcceptLoop,
}

impl StandIn {
    fn start(listener: TcpListener, token: Token) -> Self {
        let port = listener.local_addr().unwrap().port().to_string();
        let methods = Arc::new(Mutex::new(vec![]));
        let seen = Arc::clone(&methods);
        let limits = AuthLimits { timeout: Duration::from_secs(5), refused_grace: Duration::from_millis(50), ..AuthLimits::default() };
        let accepting = Gate::with_limits(token, limits)
            .spawn(listener, move |mut reader, mut writer| {
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                    let msg: Value = serde_json::from_str(&line).unwrap();
                    seen.lock().unwrap().push(msg["method"].as_str().unwrap().to_owned());
                    if writeln!(writer, "{}", json!({"id": msg["id"], "ok": true, "result": {"reached": msg["method"]}})).is_err() {
                        return;
                    }
                    line.clear();
                }
            })
            .unwrap();
        Self { port, methods, _accepting: accepting }
    }

    fn methods(&self) -> Vec<String> {
        self.methods.lock().unwrap().clone()
    }
}

fn free_listener() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").unwrap()
}

/// Run `mcp args` as a user inside `tmp`, with `variable` as `LOCALVECTOR_CONTROL_TOKEN`; send one
/// `doc_inspect` and return whether it succeeded, its standard output and its standard error.
fn bridge(tmp: &TestTokenDir, variable: Option<&str>, args: &[&str]) -> (bool, String, String) {
    let mut cmd = Command::new(BIN);
    tmp.isolate(&mut cmd, &channel());
    if let Some(value) = variable {
        cmd.env(channel().env_var(), value);
    }
    cmd.arg("mcp").args(args).env("LOCALVECTOR_NO_PREFS", "1").env("LOCALVECTOR_CONFIG_DIR", tmp.path().join("config"));
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    // One that refuses to start has closed the pipe: not this helper's error.
    let _ = writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "doc_inspect", "arguments": {}}}));
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (out.status.success(), text(&out.stdout), text(&out.stderr))
}

fn assert_reached(app: &StandIn, (ok, stdout, stderr): (bool, String, String)) {
    assert!(ok, "{stdout} {stderr}");
    let reply: Value = serde_json::from_str(stdout.lines().next().unwrap_or_default()).unwrap();
    assert_eq!(reply["result"]["isError"], false, "{reply} {stderr}");
    assert_eq!(app.methods(), ["document.inspect"]);
}

#[test]
fn the_token_comes_from_the_apps_file_or_the_flags() {
    let tmp = TestTokenDir::new("connect").unwrap();
    // The file the app writes for its port, found by itself.
    let listener = free_listener();
    let token = Token::generate().unwrap();
    tmp.child_tokens(&channel()).write_for(&listener, &token).unwrap();
    let app = StandIn::start(listener, token);
    assert_reached(&app, bridge(&tmp, None, &["--connect", &app.port]));

    let app = StandIn::start(free_listener(), Token::parse(CHOSEN).unwrap());
    assert_reached(&app, bridge(&tmp, None, &["--connect", &app.port, "--control-token", CHOSEN]));

    let listener = free_listener();
    let token = Token::generate().unwrap();
    let file = tmp.tokens().write_for(&listener, &token).unwrap();
    let app = StandIn::start(listener, token);
    assert_reached(&app, bridge(&tmp, None, &["--connect", &app.port, "--control-token-file", &file.to_string_lossy()]));
}

/// `main` takes the variable out of the environment first thing; its value still reaches the bridge.
#[test]
fn the_token_comes_from_the_variable() {
    let tmp = TestTokenDir::new("variable").unwrap();
    let app = StandIn::start(free_listener(), Token::parse(CHOSEN).unwrap());
    assert_reached(&app, bridge(&tmp, Some(CHOSEN), &["--connect", &app.port]));
}

/// A subcommand that doesn't take an option names it, never what follows its `=`: that may be a token.
#[test]
fn an_unknown_option_is_named_without_its_value() {
    let tmp = TestTokenDir::new("unknown").unwrap();
    let option = format!("--control-token={CHOSEN}");
    let mistyped = format!("--control-tokn={CHOSEN}");
    for args in [
        &[option.as_str()][..],
        &["run", &option],
        &["commands", &option],
        &["convert", &option, "out.svg"],
        &["convert", "in.svg", &option],
        &["info", &option],
        &["bench", &option],
        &["bench", "in.svg", &option],
        &["perf", &option],
        &["mcp", &mistyped],
        &["mcp", "--headless", &mistyped],
    ] {
        let mut cmd = Command::new(BIN);
        tmp.isolate(&mut cmd, &channel());
        cmd.args(args).current_dir(tmp.path()).env("LOCALVECTOR_NO_PREFS", "1").env("LOCALVECTOR_CONFIG_DIR", tmp.path().join("config"));
        let out = cmd.stdin(Stdio::null()).output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(!out.status.success(), "{}", args[0]);
        assert!(!text.contains(CHOSEN), "`{}` repeated the value", args[0]);
        assert!(text.contains("`--control-tok"), "`{}` doesn't name the option: {text}", args[0]);
    }
}

#[test]
fn help_says_how_to_give_a_file_named_like_an_option() {
    let tmp = TestTokenDir::new("help").unwrap();
    let mut cmd = Command::new(BIN);
    let out = tmp.isolate(&mut cmd, &channel()).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("./--name"));
}

#[test]
fn a_start_that_fails_says_why_on_standard_error_only() {
    let tmp = TestTokenDir::new("refused").unwrap();
    let app = StandIn::start(free_listener(), Token::generate().unwrap());
    let port = app.port.as_str();
    let file = format!("control-{port}.token");
    let wrong = "not-the-token-of-this-app-0123456789";
    for (variable, args, says) in [
        (None, &["--connect", port, "--control-token", wrong][..], "refused the control token"),
        // No token anywhere: it names where it looked.
        (None, &["--connect", port], file.as_str()),
        (Some("bad-value"), &["--connect", port], "LOCALVECTOR_CONTROL_TOKEN"),
        // Without `--connect` the variable is read too, and nothing is dialed.
        (Some("bad-value"), &[], "LOCALVECTOR_CONTROL_TOKEN"),
        (None, &["--headless", "--control-token", wrong], "--connect"),
        (None, &["--connect", "192.168.1.5:7979"], "loopback only"),
    ] {
        let (ok, stdout, stderr) = bridge(&tmp, variable, args);
        assert!(!ok && stdout.is_empty(), "{args:?}: {stdout} {stderr}");
        assert!(stderr.contains(says), "{args:?}: {stderr}");
        assert!(!stderr.contains(wrong) && !stderr.contains("bad-value"), "a token is never printed: {stderr}");
    }
    assert_eq!(app.methods(), Vec::<String>::new());
}
