//! The control server's tests: the transport after the token (deadlines, lines, replies) and the
//! channel behind the suite's gate. Every token lives in a `TestTokenDir`, removed when the test ends,
//! never in the user's profile; no test reads `LOCALVECTOR_CONTROL_TOKEN` or port 7979.

use std::sync::atomic::{AtomicBool, Ordering};

use craft_mcp::control_auth::testing::TestTokenDir;
use craft_mcp::control_auth::{BUSY_CONNECTIONS, ConnectError, REFUSED, TokenSource};
use craft_mcp::remote::Remote;

use super::*;

fn short_timeouts() -> ConnectionTimeouts {
    ConnectionTimeouts { idle: Duration::from_millis(150), line: Duration::from_millis(120), write: Duration::from_millis(150) }
}

/// How long a test waits for the server to reply or to close a connection. The wait only ends a
/// test whose server never does either; the budgets under test are 120 and 150 ms, and 1 s in the
/// persistent test. On a busy machine the server's thread can pause for seconds before or between
/// its reads and writes, and a wait of a few seconds then fails a server that closes the
/// connection on time.
const WAIT: Duration = Duration::from_secs(20);

/// The short line deadline, with idle and reply budgets longer than [`WAIT`]. On a busy machine
/// either thread can pause for more than 150 ms between connecting and sending, or between
/// starting a reply and writing it, and a short budget then closes the connection with no reply.
fn line_timeouts() -> ConnectionTimeouts {
    ConnectionTimeouts { idle: Duration::from_secs(30), write: Duration::from_secs(30), ..short_timeouts() }
}

/// The next connection to `listener`, or a failed test after [`WAIT`]: never a test that hangs.
fn accept(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => panic!("nothing connected: {e}"),
        }
    }
}

/// The gate's limits for a test: a refusal drains for 50 ms.
fn short_limits() -> AuthLimits {
    AuthLimits { refused_grace: Duration::from_millis(50), ..auth_limits() }
}

/// [`serve_socket`] on a connection of its own, as the gate hands it over once authenticated.
fn socket_fixture(
    timeouts: ConnectionTimeouts,
    handle: impl FnMut(String, Value) -> Option<Value> + Send + 'static,
) -> (TcpStream, Receiver<()>, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let (finished, done) = channel();
    let worker = std::thread::spawn(move || {
        let stream = accept(&listener);
        socket2::SockRef::from(&stream).set_send_buffer_size(4096).unwrap();
        let gate = Gate::with_limits(Token::generate().unwrap(), short_limits());
        let reader = BufReader::new(stream.try_clone().unwrap());
        serve_socket(&gate, reader, stream, timeouts, handle);
        finished.send(()).unwrap();
    });
    let client = TcpStream::connect(addr).unwrap();
    socket2::SockRef::from(&client).set_recv_buffer_size(4096).unwrap();
    client.set_read_timeout(Some(WAIT)).unwrap();
    (client, done, worker)
}

fn expect_socket_deadline(client: TcpStream, done: Receiver<()>, worker: std::thread::JoinHandle<()>) {
    let stopped = done.recv_timeout(WAIT).is_ok();
    // Always unblock the old implementation too, so a failed regression leaves no worker behind.
    let _ = client.shutdown(std::net::Shutdown::Both);
    drop(client);
    worker.join().unwrap();
    assert!(stopped, "the server retained a stalled connection beyond its transport deadline");
}

#[test]
fn idle_control_socket_releases_its_worker() {
    let (client, done, worker) = socket_fixture(short_timeouts(), |_, _| panic!("no request expected"));
    expect_socket_deadline(client, done, worker);
}

/// An idle connection is closed without a line: a client that sends its next request late
/// must not find an error waiting where its reply should be.
#[test]
fn idle_expiry_closes_without_writing_a_line() {
    let (mut client, done, worker) = socket_fixture(short_timeouts(), |_, _| panic!("no request expected"));
    let mut got = Vec::new();
    client.read_to_end(&mut got).unwrap();
    assert_eq!(String::from_utf8_lossy(&got), "", "the app wrote to an idle connection");
    expect_socket_deadline(client, done, worker);
}

/// A line that stalls is refused in words a client's author can act on, not the system's.
#[test]
fn stalled_control_line_is_refused_with_the_reason() {
    let (mut client, done, worker) = socket_fixture(line_timeouts(), |_, _| panic!("incomplete requests must not execute"));
    client.write_all(b"{\"method\":").unwrap();
    let mut line = String::new();
    BufReader::new(client.try_clone().unwrap()).read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap(),
        json!({"ok": false, "error": "request line not completed in time; closing the connection"})
    );
    expect_socket_deadline(client, done, worker);
}

#[test]
fn partial_control_line_releases_its_worker() {
    let (mut client, done, worker) = socket_fixture(short_timeouts(), |_, _| panic!("incomplete requests must not execute"));
    client.write_all(b"{\"method\":").unwrap();
    expect_socket_deadline(client, done, worker);
}

#[test]
fn trickled_control_line_has_an_absolute_deadline() {
    let (mut client, done, worker) = socket_fixture(short_timeouts(), |_, _| panic!("incomplete requests must not execute"));
    client.write_all(b"{").unwrap();
    let mut writer = client.try_clone().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let writing = Arc::clone(&stop);
    let trickle = std::thread::spawn(move || {
        while !writing.load(Ordering::SeqCst) {
            if writer.write_all(b" ").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let stopped = done.recv_timeout(WAIT).is_ok();
    stop.store(true, Ordering::SeqCst);
    // Both socket copies belong to this fixture; shutdown cleans up the baseline failure as well.
    let _ = client.shutdown(std::net::Shutdown::Both);
    trickle.join().unwrap();
    worker.join().unwrap();
    assert!(stopped, "trickled bytes restarted the line's deadline");
}

#[test]
fn a_nonreading_control_peer_cannot_retain_the_writer() {
    let payload = "x".repeat(2 * 1024 * 1024);
    let (mut client, done, worker) = socket_fixture(short_timeouts(), move |_, _| Some(json!({"ok": true, "result": payload})));
    client.write_all(b"{\"method\":\"large\"}\n").unwrap();
    expect_socket_deadline(client, done, worker);
}

/// Each request gets its own line and reply budgets. The handler takes longer than both budgets,
/// so a deadline kept from the previous request runs out. The line and reply budgets are 1 s, and
/// the idle budget is 30 s, longer than the client's [`WAIT`]: on a busy machine either thread can
/// pause for more than the short budgets of [`short_timeouts`] between starting a budget and the
/// read or write it covers.
#[test]
fn persistent_control_requests_get_fresh_transport_deadlines() {
    let timeouts = ConnectionTimeouts { idle: Duration::from_secs(30), line: Duration::from_secs(1), write: Duration::from_secs(1) };
    let (mut client, done, worker) = socket_fixture(timeouts, |_, _| {
        // Application processing is not transport time; begin the reply budget afterwards.
        std::thread::sleep(Duration::from_millis(1250));
        Some(json!({"ok": true}))
    });
    let mut reader = BufReader::new(client.try_clone().unwrap());
    for id in [1, 2] {
        // The client sends each line in one write. `writeln!` on the socket sends the JSON in many
        // small writes, and when the machine is busy, a pause of more than the line deadline between
        // two of them closes the connection.
        client.write_all(format!("{}\n", json!({"id": id, "method": "inspect"})).as_bytes()).unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), json!({"id": id, "ok": true}));
    }
    client.shutdown(std::net::Shutdown::Write).unwrap();
    done.recv_timeout(WAIT).unwrap();
    worker.join().unwrap();
}

#[test]
fn buffered_partial_control_line_also_expires() {
    let (mut client, done, worker) = socket_fixture(line_timeouts(), |_, _| Some(json!({"ok": true})));
    client.write_all(b"{\"id\":1,\"method\":\"inspect\"}\n{").unwrap();
    let mut line = String::new();
    BufReader::new(client.try_clone().unwrap()).read_line(&mut line).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["id"], 1);
    expect_socket_deadline(client, done, worker);
}

/// What the client sent in the same write as its token is served, and half a request sent so has the
/// line's deadline, not the idle one.
#[test]
fn requests_read_ahead_with_the_token_are_served_and_expire() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    client.set_read_timeout(Some(WAIT)).unwrap();
    client.write_all(b"auth\n{\"id\":1,\"method\":\"inspect\"}\n{").unwrap();
    let stream = accept(&listener);
    let (finished, done) = channel();
    let worker = std::thread::spawn(move || {
        let gate = Gate::with_limits(Token::generate().unwrap(), short_limits());
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        // The gate's read of the first line leaves the rest in the buffer.
        reader.read_line(&mut String::new()).unwrap();
        assert!(!reader.buffer().is_empty());
        serve_socket(&gate, reader, stream, line_timeouts(), |_, _| Some(json!({"ok": true})));
        finished.send(()).unwrap();
    });
    let mut line = String::new();
    BufReader::new(client.try_clone().unwrap()).read_line(&mut line).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["id"], 1);
    expect_socket_deadline(client, done, worker);
}

/// [`serve_lines`] without deadlines, the refusal written as a line of its own.
fn serve_plain<R: Read, W: Write>(read: R, mut out: W, handle: impl FnMut(String, Value) -> Option<Value>) {
    let mut reader = BufReader::new(read);
    if let Some(why) = serve_lines(&mut reader, &mut out, handle, |_| Ok(()), |_| Ok(())) {
        write_line(&mut out, &json!({"ok": false, "error": why})).unwrap();
    }
}

fn run(input: &[u8]) -> (Vec<Value>, Vec<String>) {
    let mut out = Vec::new();
    let mut calls = Vec::new();
    serve_plain(input, &mut out, |m, _p| {
        calls.push(m);
        Some(json!({"ok": true, "result": null}))
    });
    let replies = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect();
    (replies, calls)
}

/// Counts the `write` calls made on it and keeps the bytes they write.
#[derive(Default)]
struct Writes {
    calls: usize,
    bytes: Vec<u8>,
}

impl Write for Writes {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.calls += 1;
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A reply shaped like `document.inspect`'s for a layer of `n` squares in rows of 200.
fn inspect_reply(n: u64) -> Value {
    let paths: Vec<Value> = (0..n)
        .map(|k| {
            let (x, y) = ((k % 200) as f64 * 20.0, (k / 200) as f64 * 20.0);
            json!({"anchors": 4, "bounds": {"height": 10.0, "width": 10.0, "x": x, "y": y}, "closed": true, "fill": "#f4a261",
                "id": k + 2, "kind": "Path", "locked": false, "name": "<Path>", "stroke": "None", "strokeWidth": 0.0, "visible": true})
        })
        .collect();
    json!({"ok": true, "result": {"layers": [{"children": paths, "id": 1, "kind": "Layer", "name": "Layer 1"}]}})
}

/// #1725: a request its caller gave up before the app took it never runs; one the app took
/// first can't be withdrawn, and the timeout says so.
#[test]
fn a_timed_out_request_is_withdrawn_unless_it_started() {
    let (waiting, _rx) = ControlRequest::new("engine.execute", json!({}));
    assert!(timed_out(&waiting.ticket())["error"].as_str().unwrap().contains("will not run"));
    assert!(!waiting.claim(), "the app skips a withdrawn request");
    let (running, _rx) = ControlRequest::new("engine.execute", json!({}));
    assert!(running.claim());
    assert!(timed_out(&running.ticket())["error"].as_str().unwrap().contains("still running"));
    assert!(!running.claim(), "a request is taken once");
}

#[test]
fn requests_are_answered_in_order_with_ids() {
    let (r, calls) = run(b"{\"id\":1,\"method\":\"a\"}\n\n{\"id\":2,\"method\":\"b\",\"params\":{}}\r\n{\"method\":\"c\"}");
    assert_eq!(calls, ["a", "b", "c"]);
    assert_eq!(r.len(), 3);
    assert_eq!(r[0]["id"], 1);
    assert_eq!(r[1]["id"], 2);
    assert_eq!(r[2]["id"], Value::Null);
}

#[test]
fn replies_are_written_in_few_large_writes() {
    for reply in [json!({"ok": true, "result": null}), inspect_reply(2_000)] {
        let mut out = Writes::default();
        let mut once = Some(reply.clone());
        serve_plain(&b"{\"id\":1,\"method\":\"document.inspect\"}\n"[..], &mut out, |_, _| once.take());
        let mut want = reply;
        want["id"] = json!(1);
        let text = String::from_utf8(out.bytes).unwrap();
        // The writer receives the bytes that `writeln!(out, "{want}")` writes, in at most one write per 4 KiB.
        assert_eq!(text, format!("{want}\n"));
        assert!(out.calls <= text.len().div_ceil(4096), "{} writes for {} bytes", out.calls, text.len());
    }
}

#[test]
fn http_request_closes_before_the_body_runs() {
    // A browser's cross-origin `fetch` POST: the request line is rejected and the
    // connection closed, so the JSON body is never executed.
    let http = b"POST / HTTP/1.1\r\nHost: 127.0.0.1:7979\r\nOrigin: https://attacker.example\r\nContent-Type: text/plain\r\n\r\n\
            {\"id\":7,\"method\":\"engine.execute\",\"params\":{\"command\":\"file.new\",\"params\":{}}}\n";
    let (r, calls) = run(http);
    assert!(calls.is_empty(), "nothing may run: {calls:?}");
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["ok"], false);
    assert!(r[0]["error"].as_str().unwrap().contains("closing the connection"));
}

#[test]
fn non_request_json_closes_the_connection() {
    for junk in [
        &b"[1,2]\n{\"method\":\"a\"}\n"[..],
        b"{\"id\":1}\n{\"method\":\"a\"}\n",
        b"{\"method\":5}\n{\"method\":\"a\"}\n",
        b"\xff\xfe\n{\"method\":\"a\"}\n",
    ] {
        let (r, calls) = run(junk);
        assert!(calls.is_empty(), "{calls:?}");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0]["ok"], false);
    }
}

#[test]
fn a_request_before_junk_still_runs() {
    let (r, calls) = run(b"{\"method\":\"a\"}\nGET / HTTP/1.1\n{\"method\":\"b\"}\n");
    assert_eq!(calls, ["a"]);
    assert_eq!(r.len(), 2);
    assert_eq!(r[1]["ok"], false);
}

#[test]
fn overlong_line_is_refused() {
    // One byte over the limit, then a valid request: neither runs.
    let mut input = vec![b'x'; MAX_LINE + 1];
    input.extend_from_slice(b"\n{\"method\":\"a\"}\n");
    let (r, calls) = run(&input);
    assert!(calls.is_empty(), "{calls:?}");
    assert_eq!(r.len(), 1);
    assert!(r[0]["error"].as_str().unwrap().contains("longer than"));
}

#[test]
fn line_at_the_limit_is_accepted() {
    let mut buf = Vec::new();
    let line = vec![b'a'; 10];
    let mut input = line.clone();
    input.push(b'\n');
    assert_eq!(read_bounded_line(&mut &input[..], &mut buf, 10), Ok(true));
    assert_eq!(buf, line);
    assert!(read_bounded_line(&mut &[b'a'; 11][..], &mut buf, 10).is_err());
}

#[test]
fn tcp_connection_is_closed_after_junk() {
    // End to end over a real loopback socket (the transport the app uses).
    let (mut c, _done, server) = socket_fixture(ConnectionTimeouts::default(), |_, _| Some(json!({"ok": true})));
    c.write_all(b"{\"id\":7,\"method\":\"x\"}\nhello\n{\"method\":\"y\"}\n").unwrap();
    let mut text = String::new();
    c.read_to_string(&mut text).unwrap(); // returns at EOF: the server closed the connection
    drop(c);
    server.join().unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].contains("\"id\":7"));
    assert!(lines[1].contains("closing the connection"));
}

#[test]
fn ten_inspect_replies_for_10000_objects_arrive_within_20_s() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let reply = inspect_reply(10_000);
    let mut want = reply.clone();
    want["id"] = json!(1);
    let want = format!("{want}\n");
    std::thread::spawn(move || {
        let s = accept(&listener);
        let read = s.try_clone().unwrap();
        serve_plain(read, s, |_, _| Some(reply.clone()));
    });
    // The client sends each request line and reads its reply line through a `BufReader`, as `localvector_mcp::Remote` does.
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut c = TcpStream::connect(addr).unwrap();
        let mut read = BufReader::new(c.try_clone().unwrap());
        let mut lines = vec![];
        for _ in 0..10 {
            c.write_all(b"{\"id\":1,\"method\":\"document.inspect\"}\n").unwrap();
            let mut line = String::new();
            read.read_line(&mut line).unwrap();
            lines.push(line);
        }
        tx.send(lines).ok();
    });
    let lines = rx.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| panic!("ten replies did not arrive within 20 s"));
    assert!(lines.iter().all(|l| *l == want), "a reply differs from the bytes `writeln!` writes");
}

// The channel behind the gate.

/// The channel on a free port, its token generated under `tmp` (what `--control` does with the
/// user's folder), and the port.
fn open_in(tmp: &TestTokenDir, limits: AuthLimits, timeouts: ConnectionTimeouts) -> (Control, Receiver<ControlRequest>, u16) {
    let control = Control::new(None);
    let listener = bind(0, Duration::ZERO).unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = control.serve(listener, limits, timeouts, |listener| tmp.establish(listener, None)).unwrap();
    (control, requests.attach(&egui::Context::default()), port)
}

/// What `mcp --connect` sends, read from `tmp`'s folder only.
fn lookup_in(tmp: &TestTokenDir) -> TokenSource {
    TestTokenDir::lookup(&channel_name().unwrap(), tmp.tokens())
}

fn connect_to(port: u16, tmp: &TestTokenDir) -> Result<Remote, ConnectError> {
    Remote::connect_authenticated(&format!("127.0.0.1:{port}"), lookup_in(tmp))
}

/// A connection that sends `text` in one write, and everything the server answers until it closes.
fn exchange(port: u16, text: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    stream.write_all(text.as_bytes()).unwrap();
    let mut all = String::new();
    stream.read_to_string(&mut all).expect("the server answers and closes");
    all
}

/// The handshake line with `token`.
fn auth(token: &str) -> String {
    json!({"id": 1, "method": "auth", "params": {"token": token}}).to_string()
}

/// A stand-in window: it answers every request with its own method, until dropped.
struct Window {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Window {
    fn answering(requests: Receiver<ControlRequest>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                if let Ok(req) = requests.recv_timeout(Duration::from_millis(10))
                    && req.claim()
                {
                    // The client may be gone.
                    let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                }
            }
        });
        Self { stop, thread: Some(thread) }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

const RUN: &str = r#"{"id":2,"method":"engine.execute","params":{"command":"file.new","params":{}}}"#;

/// Nothing reached the window, also not a little later.
fn assert_nothing_ran(requests: &Receiver<ControlRequest>) {
    if let Ok(req) = requests.recv_timeout(Duration::from_millis(300)) {
        panic!("`{}` reached the window", req.method);
    }
}

#[test]
fn a_request_before_the_token_never_runs() {
    let tmp = TestTokenDir::new("no-auth").unwrap();
    let (_control, requests, port) = open_in(&tmp, short_limits(), ConnectionTimeouts::default());
    // A command as the first line and another behind it; then a browser's cross-origin POST.
    let http = format!("POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain\r\n\r\n{RUN}\n");
    for sent in [format!("{RUN}\n{RUN}\n"), http] {
        let answer = exchange(port, &sent);
        assert_eq!(answer.lines().collect::<Vec<_>>(), [json!({"ok": false, "error": REFUSED}).to_string()]);
    }
    assert_nothing_ran(&requests);
}

#[test]
fn a_wrong_token_is_refused_and_the_request_behind_it_never_runs() {
    let tmp = TestTokenDir::new("wrong").unwrap();
    let (_control, requests, port) = open_in(&tmp, short_limits(), ConnectionTimeouts::default());
    // The request in the same write as the token.
    let answer = exchange(port, &format!("{}\n{RUN}\n", auth("not-the-token-of-this-run-0123456789")));
    assert_eq!(answer.lines().collect::<Vec<_>>(), [json!({"ok": false, "error": REFUSED}).to_string()]);
    assert_nothing_ran(&requests);
}

#[test]
fn the_right_token_is_served_with_the_request_sent_alongside_it() {
    let tmp = TestTokenDir::new("right").unwrap();
    let (_control, requests, port) = open_in(&tmp, short_limits(), ConnectionTimeouts::default());
    let _window = Window::answering(requests);
    let token = tmp.tokens().read_port(port).expect("the token file of the port");
    // The junk behind the request ends the connection, with the reason; what follows it never runs.
    let answer = exchange(port, &format!("{}\n{RUN}\nhello\n{RUN}\n", auth(token.as_str())));
    let lines: Vec<Value> = answer.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 3, "{answer}");
    assert_eq!(lines[0], json!({"id": 1, "ok": true, "result": {"authenticated": true}}));
    assert_eq!(lines[1], json!({"id": 2, "ok": true, "result": "engine.execute"}));
    assert!(lines[2]["error"].as_str().unwrap().contains("closing the connection"), "{answer}");
    // And the suite's bridge finds the token by itself.
    let mut remote = connect_to(port, &tmp).unwrap();
    assert_eq!(remote.call("document.inspect", json!({})), Ok(json!("document.inspect")));
}

/// With all of [`MAX_CONNECTIONS`] taken, a client with the right token is told `busy`, and the request
/// it sent along never runs.
#[test]
fn a_connection_past_the_limit_is_busy_and_runs_nothing() {
    let tmp = TestTokenDir::new("busy").unwrap();
    let (_control, requests, port) = open_in(&tmp, short_limits(), ConnectionTimeouts::default());
    assert_eq!(short_limits().max_authenticated, MAX_CONNECTIONS);
    let held: Vec<Remote> = (0..MAX_CONNECTIONS).map(|n| connect_to(port, &tmp).unwrap_or_else(|e| panic!("connection {n}: {e}"))).collect();
    let token = tmp.tokens().read_port(port).unwrap();
    let answer = exchange(port, &format!("{}\n{RUN}\n", auth(token.as_str())));
    assert_eq!(answer.lines().collect::<Vec<_>>(), [json!({"ok": false, "error": BUSY_CONNECTIONS}).to_string()]);
    assert_nothing_ran(&requests);
    drop(held);
}

/// A connection the idle deadline closed gives its place to the next client.
#[test]
fn a_timed_out_connection_returns_its_place() {
    let tmp = TestTokenDir::new("place").unwrap();
    let limits = AuthLimits { max_authenticated: 1, ..short_limits() };
    let (_control, requests, port) = open_in(&tmp, limits, ConnectionTimeouts { idle: Duration::from_millis(500), ..line_timeouts() });
    let _window = Window::answering(requests);
    let held = connect_to(port, &tmp).unwrap();
    let deadline = Instant::now() + WAIT;
    let mut next = loop {
        match connect_to(port, &tmp) {
            Ok(remote) => break remote,
            Err(ConnectError::Busy(_)) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("the deadline did not free the place for the next client: {e}"),
        }
    };
    assert_eq!(next.call("ui.inspect", json!({})), Ok(json!("ui.inspect")));
    drop(held);
}

#[test]
fn the_token_file_lives_as_long_as_the_channel() {
    let tmp = TestTokenDir::new("file").unwrap();
    let (control, _requests, port) = open_in(&tmp, short_limits(), ConnectionTimeouts::default());
    let file = tmp.tokens().file_for_port(port);
    assert!(file.is_file(), "{}", file.display());
    drop(control);
    assert!(!file.exists(), "the file goes with the channel");
    assert!(bind(port, WAIT).is_ok(), "the port was closed");

    // The same through the handle, from another thread; closing twice is harmless.
    let (control, _requests, port) = open_in(&tmp, short_limits(), ConnectionTimeouts::default());
    let file = tmp.tokens().file_for_port(port);
    assert!(file.is_file());
    let handle = control.handle();
    std::thread::spawn(move || handle.close()).join().unwrap();
    assert!(!file.exists());
    drop(control);
}

/// A request that comes while the window loads waits for it: attaching the window's context asks for
/// the frame that answers it.
#[test]
fn a_request_before_the_window_is_answered_after_attach() {
    let tmp = TestTokenDir::new("early").unwrap();
    let control = Control::new(None);
    let listener = bind(0, Duration::ZERO).unwrap();
    let port = listener.local_addr().unwrap().port();
    let early = control.serve(listener, short_limits(), ConnectionTimeouts::default(), |l| tmp.establish(l, None)).unwrap();
    let mut remote = connect_to(port, &tmp).unwrap();
    let client = std::thread::spawn(move || remote.call("ui.inspect", json!({})));
    // It is in the queue before there is a window: taken out to see that, and put back.
    let req = early.requests.recv_timeout(WAIT).unwrap();
    let (queue, requests) = channel();
    queue.send(req).unwrap();
    let early = Requests { requests, ui: early.ui };

    let ctx = egui::Context::default();
    let (woken, frames) = channel();
    ctx.set_request_repaint_callback(move |_| {
        // The test may be over.
        let _ = woken.send(());
    });
    assert!(frames.try_recv().is_err());
    let requests = early.attach(&ctx);
    assert!(frames.try_recv().is_ok(), "no frame was asked for: the request would wait for an unrelated one");
    // What that frame does.
    let req = requests.try_recv().unwrap();
    assert!(req.claim());
    req.reply.send(json!({"ok": true, "result": 7})).unwrap();
    assert_eq!(client.join().unwrap(), Ok(json!(7)));
}

/// The Windows build has no standard error: the log says where the token is, and never the token.
#[test]
fn opening_the_channel_logs_the_token_file() {
    let tmp = TestTokenDir::new("log").unwrap();
    // The only test of this binary that installs the app's logger.
    let log = crate::logging::install().unwrap().attach_dir(&tmp.path().join("logs")).unwrap();
    let (_control, _requests, port) = open_in(&tmp, short_limits(), ConnectionTimeouts::default());
    let text = std::fs::read_to_string(log).unwrap();
    assert!(text.contains(&tmp.tokens().file_for_port(port).display().to_string()), "{text}");
    assert!(!text.contains(tmp.tokens().read_port(port).unwrap().as_str()), "the log has the token");
}

#[test]
fn without_a_token_the_channel_never_opens() {
    let control = Control::new(None);
    let listener = bind(0, Duration::ZERO).unwrap();
    let port = listener.local_addr().unwrap().port();
    // No chosen token and no folder to write a generated one to.
    let opened = control.serve(listener, short_limits(), ConnectionTimeouts::default(), |l| ServerToken::establish_with(l, None, None));
    let Err(e) = opened else { panic!("a channel without a token must not open") };
    assert!(e.contains("control token") && e.contains("stays closed"), "{e}");
    assert!(bind(port, WAIT).is_ok(), "the port was closed");
}

#[test]
fn a_taken_port_is_an_error_and_may_be_waited_for() {
    let held = bind(0, Duration::ZERO).unwrap();
    let port = held.local_addr().unwrap().port();
    let e = bind(port, Duration::ZERO).unwrap_err();
    assert!(e.contains(&format!("failed to bind 127.0.0.1:{port}")), "{e}");
    let letting_go = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(held);
    });
    assert!(bind(port, WAIT).is_ok(), "the port was let go meanwhile");
    letting_go.join().unwrap();
}

/// The value given to `command` for the token's variable: `None` when it says nothing about it.
fn variable_of(command: &Command) -> Option<Option<String>> {
    let name = channel_name().unwrap().env_var();
    assert_eq!(name, "LOCALVECTOR_CONTROL_TOKEN");
    command.get_envs().find(|(k, _)| *k == name.as_str()).map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
}

#[test]
fn child_processes_do_not_get_the_token_variable() {
    let mut command = Command::new("never-run");
    assert_eq!(variable_of(hide_token(&mut command)), Some(None));
}

/// The app started again in this one's place gets the port, no stale file, and the variable that `main`
/// took out of the environment.
#[cfg(feature = "wgpu")]
#[test]
fn a_new_start_takes_the_channel_over() {
    let tmp = TestTokenDir::new("again").unwrap();
    let control = Control::new(Some("a-token-the-user-chose-0123456789".into()));
    let listener = bind(0, Duration::ZERO).unwrap();
    let port = listener.local_addr().unwrap().port();
    let _requests = control.serve(listener, short_limits(), ConnectionTimeouts::default(), |l| tmp.establish(l, None)).unwrap();
    let file = tmp.tokens().file_for_port(port);
    let mut command = Command::new("never-run");
    // An app that can't be started again keeps the channel it has.
    let refused = control.handle().hand_over(&mut command, |_| Err(std::io::ErrorKind::NotFound.into()));
    assert!(refused.is_err() && file.exists() && bind(port, Duration::ZERO).is_err());
    let started = |command: &mut Command| {
        assert_eq!(variable_of(command), Some(Some("a-token-the-user-chose-0123456789".into())), "before it starts");
        assert!(file.exists(), "closed only once the new app is there to take it");
        Ok(())
    };
    control.handle().hand_over(&mut command, started).unwrap();
    assert_eq!(variable_of(&command), Some(Some("a-token-the-user-chose-0123456789".into())));
    assert!(!file.exists());
    assert!(bind(port, WAIT).is_ok());
    // Without the variable there is nothing to hand on.
    let mut command = Command::new("never-run");
    Control::new(None).handle().hand_over(&mut command, |_| Ok(())).unwrap();
    assert_eq!(variable_of(&command), None);
}

// A test process is not an app that App Nap applies to, so this checks the activity the
// channel asks for; the throttling itself shows only in a running app with its window hidden.
#[cfg(target_os = "macos")]
#[test]
fn the_control_channel_keeps_the_app_at_full_priority_on_macos() {
    use objc2_foundation::NSActivityOptions;
    let options = activity_options();
    assert!(options.contains(NSActivityOptions::LatencyCritical), "without it App Nap still lowers the priority to 20");
    assert!(options.contains(NSActivityOptions::UserInitiatedAllowingIdleSystemSleep));
    assert!(!options.contains(NSActivityOptions::IdleSystemSleepDisabled), "the channel must not keep the Mac awake");
    keep_answering();
}
