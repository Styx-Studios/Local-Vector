use std::sync::mpsc;

use craft_mcp::control_auth::testing::accept_within;
use localvector_testkit::TestDir;

use super::*;

/// How long a test waits for a connection that never comes.
const WAIT: Duration = Duration::from_secs(20);

/// A fresh folder with a file in it, and the endpoint file's path there.
fn folder() -> (PathBuf, TestDir, String) {
    let dir = TestDir::new();
    let file = dir.file("a b.svg");
    fs::write(&file, "<svg/>").unwrap();
    (dir.join(FILE_NAME), dir, file)
}

/// The running app, recorded at `path`, and the files it was handed.
fn primary(path: &Path) -> (Primary, mpsc::Receiver<Vec<String>>) {
    let (tx, rx) = mpsc::channel();
    let primary = listen(path, move |files| tx.send(files).is_ok()).unwrap();
    (primary, rx)
}

fn connect(path: &Path) -> Talk {
    let port = read_endpoint(path).unwrap().port;
    Talk::new(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap(), CLIENT_TIMEOUT).unwrap()
}

/// Connects as a launch that proves itself, and sends `message` in the place of its files; the answer.
fn send_raw(path: &Path, message: &[u8]) -> io::Result<Value> {
    let key = read_endpoint(path).unwrap().key;
    let mut talk = connect(path);
    let hello = talk.read()?;
    let theirs = text_of(&hello, "challenge").unwrap();
    talk.write(&json!({ "challenge": "ours", "proof": proof(&key, Side::Launch, theirs, "ours") }))?;
    assert!(same(talk.read()?.get("proof"), &proof(&key, Side::App, theirs, "ours")));
    talk.stream.write_all(message)?;
    talk.read()
}

#[test]
fn a_launch_hands_its_files_to_the_running_app() {
    let (path, dir, file) = folder();
    let (primary, rx) = primary(&path);
    forward(&path, &[file.clone(), dir.file("missing.svg")]).unwrap();
    assert_eq!(rx.recv_timeout(CLIENT_TIMEOUT).unwrap(), std::slice::from_ref(&file), "the missing file is left out");
    // An empty list only asks whether the app runs: nothing is delivered.
    forward(&path, &[]).unwrap();
    forward(&path, std::slice::from_ref(&file)).unwrap();
    assert_eq!(rx.recv_timeout(CLIENT_TIMEOUT).unwrap(), [file]);
    drop(primary);
    assert!(!path.exists(), "the endpoint file goes with the app");
}

/// The launch exits on `ok`, and nobody would say that the files are not there.
#[test]
fn files_that_are_not_there_go_back_to_the_launch() {
    let (path, dir, _file) = folder();
    let (_primary, rx) = primary(&path);
    assert!(forward(&path, &[dir.file("missing.svg"), dir.file("gone.svg")]).is_err());
    assert!(rx.try_recv().is_err(), "nothing was delivered");
    // The app is there all the same.
    forward(&path, &[]).unwrap();
}

#[test]
fn a_launch_without_a_file_that_is_there_only_asks() {
    let (_path, dir, file) = folder();
    let missing = dir.file("missing.svg");
    assert!(to_hand_over(std::slice::from_ref(&missing)).is_empty());
    let some = [missing, file];
    assert_eq!(to_hand_over(&some), some);
}

/// A launch whose files are all missing says so in a window of its own, and leaves the running app the one that
/// later launches find.
#[test]
fn a_launch_with_only_missing_files_does_not_take_the_running_apps_place() {
    let (path, dir, file) = folder();
    let (_primary, rx) = primary(&path);
    assert!(matches!(start_at(&path, false, &[dir.file("missing.svg")]), Start::Running(None)));
    assert!(rx.try_recv().is_err(), "nothing was delivered");
    assert!(matches!(start_at(&path, false, std::slice::from_ref(&file)), Start::Forwarded));
    assert_eq!(rx.recv_timeout(CLIENT_TIMEOUT).unwrap(), std::slice::from_ref(&file));
    // `--new-instance` keeps even a file that is there.
    assert!(matches!(start_at(&path, true, &[file]), Start::Running(None)));
    assert!(rx.try_recv().is_err(), "nothing was delivered");
}

/// Whoever connects without having read the file learns nothing that it could use, and hands nothing over.
#[test]
fn a_stranger_gets_a_challenge_and_nothing_else() {
    let (path, _dir, file) = folder();
    let (_primary, rx) = primary(&path);
    let key = read_endpoint(&path).unwrap().key;
    let mut before = Vec::new();
    for attempt in ["no proof", "a wrong proof", "the app's own proof", "an old proof"] {
        let mut talk = connect(&path);
        let hello = talk.read().unwrap();
        assert_eq!(hello.as_object().unwrap().keys().collect::<Vec<_>>(), ["challenge"], "nothing comes with it");
        let theirs = text_of(&hello, "challenge").unwrap().to_owned();
        assert!(!hello.to_string().contains(&key) && !before.contains(&theirs));
        let answer = match attempt {
            "no proof" => json!({ "challenge": "ours", "files": [file] }),
            "a wrong proof" => json!({ "challenge": "ours", "proof": proof("another key", Side::Launch, &theirs, "ours") }),
            "the app's own proof" => json!({ "challenge": "ours", "proof": proof(&key, Side::App, &theirs, "ours") }),
            _ => json!({ "challenge": "ours", "proof": proof(&key, Side::Launch, &before[0], "ours") }),
        };
        before.push(theirs);
        talk.write(&answer).unwrap();
        // The app may close before the files get there.
        let _ = talk.write(&json!({ "files": [file] }));
        assert!(talk.read().is_err(), "{attempt}: answered");
    }
    assert!(rx.try_recv().is_err(), "nothing was delivered");
    // The listener still serves a launch.
    forward(&path, std::slice::from_ref(&file)).unwrap();
    assert_eq!(rx.recv_timeout(CLIENT_TIMEOUT).unwrap(), [file]);
}

#[test]
fn garbage_and_oversized_messages_are_refused() {
    let (path, _dir, file) = folder();
    let (_primary, rx) = primary(&path);
    assert!(send_raw(&path, b"not json\n").is_err());
    assert!(send_raw(&path, &vec![b'a'; MAX_MESSAGE as usize + 5000]).is_err());
    let many = format!("{}\n", json!({ "files": vec![file.clone(); MAX_FILES + 1] }));
    assert!(send_raw(&path, many.as_bytes()).is_err());
    let relative = format!("{}\n", json!({ "files": ["a b.svg", 7] }));
    assert_eq!(send_raw(&path, relative.as_bytes()).unwrap(), json!({ "ok": false }));
    assert!(rx.try_recv().is_err(), "nothing was delivered");
}

/// A program that connects and says nothing, or a byte at a time, keeps no launch waiting, and is let go.
#[test]
fn a_silent_program_does_not_hold_the_launches() {
    let (path, _dir, file) = folder();
    let (_primary, rx) = primary(&path);
    let mut mute: Vec<Talk> = (1..MAX_CLIENTS).map(|_| connect(&path)).collect();
    for talk in &mut mute {
        talk.read().unwrap();
    }
    let started = Instant::now();
    forward(&path, std::slice::from_ref(&file)).unwrap();
    assert!(started.elapsed() < SERVER_TIMEOUT, "it waited for the silent ones");
    assert_eq!(rx.recv_timeout(CLIENT_TIMEOUT).unwrap(), [file]);
    // A byte now and then buys no time.
    let mut slow = mute.pop().unwrap();
    while slow.stream.write_all(b" ").is_ok() {
        assert!(started.elapsed() < SERVER_TIMEOUT * 4, "still served");
        std::thread::sleep(Duration::from_millis(100));
    }
    for talk in &mut mute {
        assert!(talk.read().is_err());
    }
}

/// With every place taken the launch opens its files itself instead of waiting.
#[test]
fn one_launch_too_many_opens_its_own_window() {
    let serving = Arc::new(AtomicUsize::new(0));
    let places: Vec<Place> = (0..MAX_CLIENTS).map(|_| Place::take(&serving).unwrap()).collect();
    assert!(Place::take(&serving).is_none());
    drop(places);
    assert!(Place::take(&serving).is_some());
}

/// The launch exits only when the window will open the files: not when it is closing.
#[test]
fn a_window_that_is_closing_takes_no_files() {
    let (path, _dir, file) = folder();
    let primary = listen(&path, |_| false).unwrap();
    assert!(forward(&path, std::slice::from_ref(&file)).is_err());
    drop(primary);
}

#[test]
fn a_stale_endpoint_file_is_ignored_and_replaced() {
    let (path, _dir, file) = folder();
    // Nobody listens on the recorded port any more: held here without listening, so no other program
    // can take it.
    let held = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
    held.bind(&std::net::SocketAddr::from((Ipv4Addr::LOCALHOST, 0)).into()).unwrap();
    let port = held.local_addr().unwrap().as_socket().unwrap().port();
    write_endpoint(&path, &json!({ "port": port, "key": "k" })).unwrap();
    assert!(forward(&path, std::slice::from_ref(&file)).is_err());
    // A listener that doesn't hold the key gets neither it nor the paths, whatever it answers.
    let impostor = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = impostor.local_addr().unwrap().port();
    write_endpoint(&path, &json!({ "port": port, "key": "the key" })).unwrap();
    let heard = std::thread::spawn(move || {
        let mut talk = Talk::new(accept_within(&impostor, WAIT).unwrap().0, CLIENT_TIMEOUT).unwrap();
        talk.write(&json!({ "challenge": "c" })).unwrap();
        let answer = talk.read().unwrap();
        // The launch's own proof, sent back.
        talk.write(&json!({ "proof": answer["proof"] })).unwrap();
        (answer.to_string(), talk.read().ok())
    });
    assert!(forward(&path, std::slice::from_ref(&file)).is_err());
    let (answer, files) = heard.join().unwrap();
    assert!(!answer.contains("the key") && !answer.contains("a b.svg"), "{answer}");
    assert_eq!(files, None);
    // Garbage in the file is no endpoint either, nor is one without a key.
    fs::write(&path, b"\xff not json").unwrap();
    assert!(forward(&path, std::slice::from_ref(&file)).is_err());
    write_endpoint(&path, &json!({ "port": port, "key": "" })).unwrap();
    assert!(read_endpoint(&path).is_none());
    // A new primary replaces the stale file.
    let (_primary, rx) = primary(&path);
    forward(&path, std::slice::from_ref(&file)).unwrap();
    assert_eq!(rx.recv_timeout(CLIENT_TIMEOUT).unwrap(), [file]);
}

/// The version before the challenge wrote `token` and `hello`, and read only them: neither version finds an
/// app to hand files to in the other's file, so each opens its own, without waiting.
#[test]
fn an_older_version_beside_this_one_opens_its_own_window() {
    let (path, _dir, file) = folder();
    write_endpoint(&path, &json!({ "port": 1, "token": "t", "hello": "h" })).unwrap();
    assert!(read_endpoint(&path).is_none());
    let (_primary, _rx) = primary(&path);
    let written: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(written.get("token").is_none() && written.get("hello").is_none(), "{written}");
    assert!(forward(&path, std::slice::from_ref(&file)).is_ok());
}

#[test]
fn a_replaced_endpoint_file_stays_when_the_earlier_app_ends() {
    let (path, _dir, _) = folder();
    let (first, _rx1) = primary(&path);
    let (_second, _rx2) = primary(&path);
    let second_key = read_endpoint(&path).unwrap().key;
    drop(first);
    assert_eq!(read_endpoint(&path).map(|e| e.key), Some(second_key));
}

/// RFC 4231, test cases 2 and 6 (a key longer than the hash's block).
#[test]
fn the_keyed_hash_is_the_standard_one() {
    let hex = |bytes: [u8; 32]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let short = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
    assert_eq!(hex(short), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    let long = hmac_sha256(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First");
    assert_eq!(hex(long), "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");
}

#[cfg(unix)]
#[test]
fn the_endpoint_file_is_the_users_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let (path, _dir, _) = folder();
    let _primary = primary(&path);
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
}
