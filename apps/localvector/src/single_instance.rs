//! One app per user (#4892): a file opened from the file manager (double-click, Open With, a drop
//! on the executable) while Local Vector runs opens as a new document tab in the running app, which
//! comes to the front, instead of in a second app.
//!
//! The running app (the primary) listens on a loopback port and records the port and a random key in
//! `instance.json` next to the preferences (owner-only on Unix; on Windows the settings folder is the
//! user's own). Whoever connects, a launch with files or anything else on the computer, gets a random
//! challenge and nothing more until it proves that it read the file: a launch answers with its own challenge
//! and the keyed hash of both ([`proof`]). The primary checks it and answers with the other hash of the
//! pair, which only the holder of the key can make; only then does the launch send the absolute paths of its
//! files, one JSON line. The primary keeps the paths that are existing files, queues them and acknowledges;
//! the launch exits on that word alone. When none of the files is there it refuses them: the launch then opens
//! a window of its own, which says what is wrong with each. The key itself is never sent. Anything else (no
//! file, no listener, a wrong proof, no answer) starts the launch as its own app, which replaces a stale file:
//! a file may then open twice, never nowhere. Nothing received is ever run.
//!
//! A version before this exchange and one with it don't understand each other's file, on purpose: each then
//! opens the files it was given in a window of its own, at once.
//!
//! Runs that start many apps side by side (`--control`, `LOCALVECTOR_NO_PREFS`) neither forward
//! nor listen, and `--new-instance` opens a launch's files in an app of its own. macOS hands files
//! opened from Finder to the running app itself (`open_documents`), so this is off there.

use std::fs::{self, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use craft_mcp::control_auth::{Token, constant_time_eq};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::prefs::{prefs_enabled, prefs_path};

/// The endpoint file, next to the preferences.
const FILE_NAME: &str = "instance.json";
/// The longest message either side reads, and the longest endpoint file.
const MAX_MESSAGE: u64 = 64 * 1024;
/// The most files one launch hands over.
const MAX_FILES: usize = 256;
/// A live primary's kernel accepts at once, even while its window is busy; a stale port on Windows
/// would otherwise retry for about two seconds.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
/// How long the primary gives one launch, from the first word to the last. Each has a thread of its own, so
/// one that says nothing keeps no other waiting.
const SERVER_TIMEOUT: Duration = Duration::from_secs(2);
/// The most launches served at once. One more is let go without a word, and opens its files itself.
const MAX_CLIENTS: usize = 8;
/// How long a launch waits on the primary, in all.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(5);

/// Paths handed over by later launches that the UI hasn't opened yet.
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The UI to wake when files arrive (unset until the window exists; the first frame opens them).
static UI: OnceLock<egui::Context> = OnceLock::new();
/// The window is closing: nobody opens files that arrive from now on ([`refuse_more`]).
static CLOSING: AtomicBool = AtomicBool::new(false);

/// What this launch does about an app already running.
pub enum Start {
    /// The running app took the files: this launch exits.
    Forwarded,
    /// This launch runs; `Some` while it is the app later launches hand their files to.
    Running(Option<Primary>),
}

/// Hand `files` to the app already running, or become the app later launches hand theirs to.
/// `automation`: started with `--control`.
pub fn start(automation: bool, new_instance: bool, files: &[String]) -> Start {
    if automation || !prefs_enabled() {
        return Start::Running(None);
    }
    match prefs_path().and_then(|p| Some(p.parent()?.join(FILE_NAME))) {
        Some(path) => start_at(&path, new_instance, files),
        None => Start::Running(None),
    }
}

/// [`start`], with the endpoint file at `path`.
fn start_at(path: &Path, new_instance: bool, files: &[String]) -> Start {
    // With nothing to hand over, the same exchange only asks whether an app is running.
    let send: &[String] = if new_instance { &[] } else { to_hand_over(files) };
    match forward(path, send) {
        Ok(()) if send.is_empty() => Start::Running(None),
        Ok(()) => Start::Forwarded,
        Err(e) => {
            log::debug!("no running Local Vector to hand files to ({e})");
            Start::Running(listen(path, queue))
        }
    }
}

/// What of `files` to offer the running app: nothing when none is there, since it would refuse them all. This
/// launch then says so in a window of its own, and the running app stays the one that later launches find.
fn to_hand_over(files: &[String]) -> &[String] {
    if files.iter().any(|f| Path::new(f).is_file()) { files } else { &[] }
}

/// Wake `ctx` when files arrive from later launches.
pub fn set_ui(ctx: &egui::Context) {
    // Set once; a second call would hand over the same context.
    let _ = UI.set(ctx.clone());
}

/// The paths later launches handed over since the last call.
pub fn take() -> Vec<String> {
    std::mem::take(&mut *PENDING.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The window closes: a launch from now on is told no, and opens its files itself.
pub fn refuse_more() {
    // Under the queue's lock, so that no file goes in once this returns.
    let pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
    CLOSING.store(true, Ordering::Relaxed);
    // Between the last frame and this: a few milliseconds.
    for file in pending.iter() {
        log::warn!("the window closed before it opened {file}");
    }
}

/// Whether the window will open `files`.
fn queue(files: Vec<String>) -> bool {
    let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
    if CLOSING.load(Ordering::Relaxed) {
        return false;
    }
    pending.extend(files);
    drop(pending);
    if let Some(ctx) = UI.get() {
        ctx.request_repaint();
    }
    true
}

/// This app is the one recorded in the endpoint file; dropping it removes the file, unless a later
/// app has replaced it since.
pub struct Primary {
    path: PathBuf,
    key: String,
}

impl Drop for Primary {
    fn drop(&mut self) {
        if read_endpoint(&self.path).is_some_and(|e| e.key == self.key) {
            // Best effort: a file left behind is stale, and the next launch replaces it.
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// What the endpoint file holds.
struct Endpoint {
    port: u16,
    key: String,
}

/// Which side of the exchange a proof is from, so that neither can be sent back as the other's.
#[derive(Clone, Copy)]
enum Side {
    Launch,
    App,
}

/// The proof that `side` holds `key`, for this exchange alone: HMAC-SHA-256 (RFC 2104) over the side and
/// both challenges, in hexadecimal.
fn proof(key: &str, side: Side, app_challenge: &str, launch_challenge: &str) -> String {
    let side = match side {
        Side::Launch => "launch",
        Side::App => "app",
    };
    // JSON keeps the three apart whatever is in them: the launch chose one.
    hmac_sha256(key.as_bytes(), json!([side, app_challenge, launch_challenge]).to_string().as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut padded = [0_u8; BLOCK];
    let hashed;
    let key = if key.len() > BLOCK {
        hashed = Sha256::digest(key);
        hashed.as_slice()
    } else {
        key
    };
    padded.iter_mut().zip(key).for_each(|(p, k)| *p = *k);
    let inner = Sha256::new().chain_update(padded.map(|b| b ^ 0x36)).chain_update(message).finalize();
    Sha256::new().chain_update(padded.map(|b| b ^ 0x5c)).chain_update(inner).finalize().into()
}

fn random() -> io::Result<String> {
    Token::generate().map(|t| t.as_str().to_owned())
}

fn invalid(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn read_endpoint(path: &Path) -> Option<Endpoint> {
    let mut text = String::new();
    fs::File::open(path).ok()?.take(MAX_MESSAGE).read_to_string(&mut text).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let port = u16::try_from(v.get("port")?.as_u64()?).ok().filter(|p| *p != 0)?;
    // An empty key is no key: anybody has it.
    let key = v.get("key")?.as_str().filter(|k| !k.is_empty())?.to_owned();
    Some(Endpoint { port, key })
}

/// Hand `files` (made absolute against this launch's folder) to the app recorded at `path`; `Ok`
/// once it acknowledged them.
fn forward(path: &Path, files: &[String]) -> io::Result<()> {
    let endpoint = read_endpoint(path).ok_or_else(|| invalid("no endpoint file"))?;
    let files = files.iter().map(|f| std::path::absolute(f).map(|p| p.to_string_lossy().into_owned())).collect::<io::Result<Vec<_>>>()?;
    let stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, endpoint.port).into(), CONNECT_TIMEOUT)?;
    let mut talk = Talk::new(stream, CLIENT_TIMEOUT)?;
    let theirs = talk.read()?;
    let theirs = text_of(&theirs, "challenge").ok_or_else(|| invalid("the listener isn't Local Vector"))?;
    let ours = random()?;
    talk.write(&json!({ "challenge": ours, "proof": proof(&endpoint.key, Side::Launch, theirs, &ours) }))?;
    // The paths go only to a listener that holds the key.
    if !same(talk.read()?.get("proof"), &proof(&endpoint.key, Side::App, theirs, &ours)) {
        return Err(invalid("the listener isn't Local Vector"));
    }
    talk.write(&json!({ "files": files }))?;
    match talk.read()?.get("ok") {
        Some(Value::Bool(true)) => Ok(()),
        _ => Err(invalid("refused")),
    }
}

/// Listen for later launches and record this app at `path`; each launch's files go to `deliver`, which says
/// whether they will be opened.
/// `None` when that fails (logged): the app then runs on its own, as before.
fn listen(path: &Path, deliver: impl Fn(Vec<String>) -> bool + Send + Sync + 'static) -> Option<Primary> {
    try_listen(path, deliver).inspect_err(|e| log::warn!("files opened while Local Vector runs will open in another window: {e}")).ok()
}

fn try_listen(path: &Path, deliver: impl Fn(Vec<String>) -> bool + Send + Sync + 'static) -> io::Result<Primary> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let key = random()?;
    write_endpoint(path, &json!({ "port": port, "key": key }))?;
    // From here on a failure removes the file again.
    let primary = Primary { path: path.to_path_buf(), key: key.clone() };
    let shared = Arc::new((key, deliver));
    let serving = Arc::new(AtomicUsize::new(0));
    std::thread::Builder::new().name("open-files-listener".into()).spawn(move || {
        for stream in listener.incoming() {
            let stream = match stream {
                Ok(stream) => stream,
                Err(e) => {
                    log::warn!("a launch with files could not connect: {e}");
                    // An accept that keeps failing (out of handles) doesn't spin.
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
            };
            let Some(place) = Place::take(&serving) else {
                log::warn!("too many programs connected to hand over files: one more let go");
                continue;
            };
            let shared = Arc::clone(&shared);
            let served = std::thread::Builder::new().name("open-files".into()).spawn(move || {
                let _place = place;
                if let Err(e) = receive(stream, &shared.0, &shared.1) {
                    log::warn!("refused files from another launch: {e}");
                }
            });
            if let Err(e) = served {
                log::warn!("no thread for a launch with files: {e}");
            }
        }
    })?;
    Ok(primary)
}

/// One of the [`MAX_CLIENTS`] places, given back when dropped.
struct Place(Arc<AtomicUsize>);

impl Place {
    fn take(serving: &Arc<AtomicUsize>) -> Option<Self> {
        // Counted first; one too many is dropped here, which gives its place back.
        let place = Self(Arc::clone(serving));
        (serving.fetch_add(1, Ordering::Relaxed) < MAX_CLIENTS).then_some(place)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Serve one launch: challenge it, check its proof, answer with this app's, and hand the paths that are
/// existing files to `deliver`. The launch hears `ok` only after that: it exits on it. Of files none of which is
/// there nobody would say a word, so they are not `ok`.
fn receive(stream: TcpStream, key: &str, deliver: &impl Fn(Vec<String>) -> bool) -> io::Result<()> {
    let mut talk = Talk::new(stream, SERVER_TIMEOUT)?;
    let ours = random()?;
    talk.write(&json!({ "challenge": ours }))?;
    let answer = talk.read()?;
    let theirs = text_of(&answer, "challenge").ok_or_else(|| invalid("no challenge"))?;
    if !same(answer.get("proof"), &proof(key, Side::Launch, &ours, theirs)) {
        return Err(invalid("wrong proof"));
    }
    talk.write(&json!({ "proof": proof(key, Side::App, &ours, theirs) }))?;
    let message = talk.read()?;
    let files = message.get("files").and_then(Value::as_array).ok_or_else(|| invalid("no file list"))?;
    if files.len() > MAX_FILES {
        return Err(invalid("too many files"));
    }
    // An empty list only asks whether the app runs.
    let asks = files.is_empty();
    let files: Vec<String> = files
        .iter()
        .filter_map(Value::as_str)
        .filter(|f| {
            let p = Path::new(f);
            let ok = p.is_absolute() && p.is_file();
            if !ok {
                log::warn!("another launch named {f}, which isn't a file");
            }
            ok
        })
        .map(str::to_owned)
        .collect();
    let taken = if files.is_empty() { asks } else { deliver(files) };
    talk.write(&json!({ "ok": taken }))
}

fn text_of<'a>(message: &'a Value, key: &str) -> Option<&'a str> {
    message.get(key)?.as_str()
}

/// One exchange of JSON lines, with a time for all of it: a peer that sends a byte now and then gets no
/// more than one that is silent.
struct Talk {
    stream: TcpStream,
    until: Instant,
    /// Read past the last line.
    ahead: Vec<u8>,
}

impl Talk {
    fn new(stream: TcpStream, time: Duration) -> io::Result<Self> {
        let until = Instant::now().checked_add(time).ok_or_else(|| invalid("no such time"))?;
        Ok(Self { stream, until, ahead: Vec::new() })
    }

    fn left(&self) -> io::Result<Duration> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() { Err(io::ErrorKind::TimedOut.into()) } else { Ok(left) }
    }

    /// The next line, of at most [`MAX_MESSAGE`] bytes.
    fn read(&mut self) -> io::Result<Value> {
        loop {
            if let Some(end) = self.ahead.iter().position(|b| *b == b'\n') {
                let rest = self.ahead.split_off(end + 1);
                let line = std::mem::replace(&mut self.ahead, rest);
                return serde_json::from_slice(&line).map_err(|e| invalid(&e.to_string()));
            }
            if self.ahead.len() as u64 >= MAX_MESSAGE {
                return Err(invalid("message too long"));
            }
            self.stream.set_read_timeout(Some(self.left()?))?;
            let mut chunk = [0_u8; 4096];
            let n = self.stream.read(&mut chunk)?;
            if n == 0 {
                return Err(invalid("message cut short"));
            }
            self.ahead.extend(chunk.iter().take(n));
        }
    }

    fn write(&mut self, message: &Value) -> io::Result<()> {
        let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
        line.push(b'\n');
        self.stream.set_write_timeout(Some(self.left()?))?;
        self.stream.write_all(&line)
    }
}

/// `given` is the string `expected`, compared in constant time.
fn same(given: Option<&Value>, expected: &str) -> bool {
    given.and_then(Value::as_str).is_some_and(|g| constant_time_eq(g.as_bytes(), expected.as_bytes()))
}

/// Replace `path` with `endpoint` at once (a temporary file renamed over it), readable only by the
/// user on Unix.
fn write_endpoint(path: &Path, endpoint: &Value) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    // A leftover of an earlier app with the same process id; `create_new` sets the mode below.
    let _ = fs::remove_file(&tmp);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let bytes = serde_json::to_vec(endpoint).map_err(io::Error::other)?;
    let written = options.open(&tmp).and_then(|mut f| f.write_all(&bytes)).and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        // Best effort: the temporary file is all there is to clean up.
        let _ = fs::remove_file(&tmp);
    }
    written
}

#[cfg(test)]
#[path = "single_instance/tests.rs"]
mod tests;
