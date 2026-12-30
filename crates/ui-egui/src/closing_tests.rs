//! What holds an update back, what the end of the session writes, and whose the keyboard is under
//! the card of an update.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, Pos2};
use localvector_engine::Session;
use localvector_engine::cmd::recovery::{FolderStore, Lock, MemoryStore, RecoveryStore};
use localvector_testkit::TestDir;
use serde_json::{Value, json};

use super::{Close, Progress, STUCK};
use crate::state::Dialog;
use crate::test_window::Window;
use crate::tests_picks::off_the_ui_thread;
use crate::{LocalvectorApp, Services, background, recovery, updates_ui};

/// A store in memory whose disk can be full, or slow, or not answer.
#[derive(Default)]
struct Disk {
    copies: MemoryStore,
    full: AtomicBool,
    /// Held by the test: a write waits for it.
    busy: Mutex<()>,
    /// Nothing is read either: a folder on a network that is gone.
    gone: AtomicBool,
}

impl Disk {
    /// Waits while the folder is gone, but not for ever: a test that waits here has to fail.
    fn answer(&self) {
        let start = Instant::now();
        while self.gone.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl RecoveryStore for Disk {
    fn list(&self) -> Result<Vec<String>, String> {
        self.answer();
        self.copies.list()
    }
    fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        self.answer();
        self.copies.read(name)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let _busy = self.busy.lock().unwrap();
        if self.full.load(Ordering::SeqCst) {
            return Err("the disk is full".into());
        }
        self.copies.write(name, bytes)
    }
    fn remove(&self, name: &str) -> Result<(), String> {
        self.copies.remove(name)
    }
    fn location(&self) -> String {
        self.copies.location()
    }
    fn lock(&self, area: &str) -> Result<Lock, String> {
        self.answer();
        self.copies.lock(area)
    }
}

/// An app that keeps its recovery copies in `store`, with nothing open.
fn app_in(store: Arc<dyn RecoveryStore>) -> LocalvectorApp {
    LocalvectorApp::new(Session::new(), Services { recovery_store: Some(store), ..Default::default() })
}

/// A new document; `dirty`: with a rectangle in it.
fn new_doc(app: &mut LocalvectorApp, dirty: bool) {
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    if dirty {
        rectangle(app);
    }
}

fn rectangle(app: &mut LocalvectorApp) {
    app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 50, "height": 20})).unwrap();
}

fn copies(store: &dyn RecoveryStore) -> usize {
    store.list().unwrap().iter().filter(|n| n.ends_with(".vectorcraft")).count()
}

/// The documents the next launch after a session that ended offers: their titles and how many
/// objects each has.
fn next_launch(store: Arc<dyn RecoveryStore>) -> Vec<(String, usize)> {
    let mut app = app_in(store);
    if !recovery::offer(&mut app) {
        return vec![];
    }
    crate::dialogs::confirm(&mut app).unwrap();
    let mut offered: Vec<_> = app.session.documents().iter().map(|d| (d.title(), d.doc.node_count())).collect();
    offered.sort();
    offered
}

/// Both notices of a session that ends, with preferences to write.
fn session_ends(app: &mut LocalvectorApp) -> usize {
    let mut saves = 0;
    app.save_for_session_end(|_| saves += 1);
    let left = app.save_for_session_end(|_| saves += 1);
    assert_eq!(saves, 2, "the preferences are written at both notices");
    left
}

#[test]
fn the_end_of_the_session_keeps_every_changed_document() {
    let store = Arc::new(MemoryStore::default());
    let mut app = app_in(store.clone());
    // The timer is off, and complex documents are left out of it: neither matters now.
    app.session.prefs.autosave_recovery = false;
    app.session.prefs.recovery_off_for_complex = true;
    new_doc(&mut app, true);
    new_doc(&mut app, false);
    new_doc(&mut app, true);
    rectangle(&mut app);
    let nodes = |app: &LocalvectorApp, i: usize| app.session.documents()[i].doc.node_count();
    let expected = vec![("Untitled-1 [Recovered]".to_string(), nodes(&app, 0)), ("Untitled-3 [Recovered]".to_string(), nodes(&app, 2))];
    assert_eq!(session_ends(&mut app), 0);
    assert!(app.ui.dialog.is_none(), "nobody would answer a question");
    drop(app);
    assert_eq!(next_launch(store), expected);
}

#[test]
fn the_copies_reach_the_disk() {
    let dir = TestDir::new();
    let folder = dir.file("recovery");
    let mut app = app_in(Arc::new(FolderStore::new(folder.clone())));
    new_doc(&mut app, true);
    assert_eq!(session_ends(&mut app), 0);
    drop(app);
    assert_eq!(next_launch(Arc::new(FolderStore::new(folder))).len(), 1);
}

#[test]
fn a_complex_document_is_kept_too() {
    let store = Arc::new(MemoryStore::default());
    let mut app = app_in(store.clone());
    app.session.prefs.recovery_off_for_complex = true;
    new_doc(&mut app, true);
    // Over the limit the preference has, without the time it takes to draw as much.
    let st = app.session.doc_mut().unwrap();
    let doc = Arc::make_mut(&mut st.doc);
    let layer = Arc::make_mut(&mut doc.layers[0]);
    let object = layer.children().unwrap()[0].clone();
    let first = 1_000_000;
    let many = (0..=localvector_engine::cmd::recovery::COMPLEX_OBJECTS as u64).map(|n| {
        let mut object = object.clone();
        Arc::make_mut(&mut object).id = localvector_doc::NodeId(first + n);
        object
    });
    layer.children_mut().unwrap().extend(many);
    app.run("file.recovery.save", json!({})).unwrap();
    assert_eq!(copies(store.as_ref()), 0, "the timer leaves it out");
    // As long as it takes: a debug build is slow.
    app.save_for_session_end(|_| {});
    app.finish_last_copies(Some(Instant::now() + Duration::from_secs(120)));
    assert_eq!(copies(store.as_ref()), 1);
}

#[test]
fn only_what_changed_is_written_again() {
    let store = Arc::new(MemoryStore::default());
    let mut app = app_in(store.clone());
    new_doc(&mut app, true);
    app.save_for_session_end(|_| {});
    let read = || store.list().unwrap().iter().find(|n| n.ends_with(".vectorcraft")).map(|n| store.read(n).unwrap()).unwrap();
    let first = app.session.doc().unwrap().recovery.clone().expect("copied");
    app.save_for_session_end(|_| {});
    let again = app.session.doc().unwrap().recovery.clone().unwrap();
    assert!(Arc::ptr_eq(&first.doc, &again.doc), "unchanged: the copy stands");
    let before = read();
    rectangle(&mut app);
    app.save_for_session_end(|_| {});
    assert_ne!(read(), before, "changed: written again");
    assert_eq!(copies(store.as_ref()), 1);
}

#[test]
fn a_copy_the_disk_refused_is_tried_again() {
    let store = Arc::new(Disk::default());
    let mut app = app_in(store.clone());
    new_doc(&mut app, true);
    store.full.store(true, Ordering::SeqCst);
    assert_eq!(app.save_for_session_end(|_| {}), 0, "refused, not under way");
    assert_eq!(copies(store.as_ref()), 0);
    store.full.store(false, Ordering::SeqCst);
    app.save_for_session_end(|_| {});
    assert_eq!(copies(store.as_ref()), 1);
}

#[test]
fn a_slow_disk_does_not_hold_the_session() {
    let store = Arc::new(Disk::default());
    let mut app = app_in(store.clone());
    new_doc(&mut app, true);
    let busy = store.busy.lock().unwrap();
    let mut saved = false;
    let start = Instant::now();
    assert_eq!(app.save_for_session_end(|_| saved = true), 1, "still being written");
    assert!(saved, "the preferences don't wait for the copies");
    let took = start.elapsed();
    assert!(took < Duration::from_secs(4), "it took {took:?} of the five seconds there are");
    // The second notice waits for the same copy instead of starting another.
    assert_eq!(app.save_for_session_end(|_| {}), 1);
    drop(busy);
    // The session goes on after all: the app picks the copy up.
    app.finish_last_copies(Some(Instant::now() + Duration::from_secs(30)));
    assert_eq!(copies(store.as_ref()), 1);
    assert!(app.session.doc().unwrap().recovery.is_some());
}

#[test]
fn a_recovery_folder_that_is_gone_holds_neither_the_preferences_nor_the_session() {
    let store = Arc::new(Disk::default());
    let mut app = app_in(store.clone());
    new_doc(&mut app, true);
    store.gone.store(true, Ordering::SeqCst);
    let start = Instant::now();
    let mut saved = None;
    assert_eq!(app.save_for_session_end(|_| saved = Some(start.elapsed())), 0, "nothing could be started");
    let took = start.elapsed();
    let saved = saved.expect("the preferences are written");
    assert!(saved < Duration::from_secs(1), "the preferences waited {saved:?} for the folder");
    assert!(took < Duration::from_secs(4), "it took {took:?} of the five seconds there are");
    // It is back by the second notice.
    store.gone.store(false, Ordering::SeqCst);
    app.save_for_session_end(|_| {});
    assert_eq!(copies(store.as_ref()), 1);
}

/// The settings are on a network that is gone and the recovery folder on a good disk: the copies are written
/// while the preferences hang.
#[test]
fn preferences_that_hang_do_not_keep_the_copies_from_being_written() {
    let copied_meanwhile = || {
        let store = Arc::new(MemoryStore::default());
        let mut app = app_in(store.clone());
        new_doc(&mut app, true);
        let mut copied = false;
        app.save_for_session_end(|_| {
            let start = Instant::now();
            while !copied && start.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(10));
                copied = copies(store.as_ref()) == 1;
            }
        });
        copied
    };
    // The folder has a fifth of a second to answer: a busy machine may need another go.
    assert!((0..5).any(|_| copied_meanwhile()), "the copies wait for the preferences");
}

/// The recovery folder doesn't answer in time to go first: its copies come after the preferences, in the same
/// notice.
#[test]
fn a_recovery_folder_that_answers_late_gets_its_copies_after_the_preferences() {
    let store = Arc::new(Disk::default());
    let mut app = app_in(store.clone());
    new_doc(&mut app, true);
    store.gone.store(true, Ordering::SeqCst);
    let mut before = None;
    app.save_for_session_end(|_| {
        before = Some(copies(&store.copies));
        store.gone.store(false, Ordering::SeqCst);
    });
    assert_eq!(before, Some(0), "the preferences are written first");
    app.finish_last_copies(Some(Instant::now() + Duration::from_secs(30)));
    assert_eq!(copies(store.as_ref()), 1);
}

/// The end of the session was called off with a copy on its way to a slow disk, and the person quits without
/// saving: the copy that arrives later is not offered at the next launch.
#[test]
fn dont_save_goes_for_a_copy_still_being_written() {
    let store = Arc::new(Disk::default());
    let mut app = app_in(store.clone());
    new_doc(&mut app, true);
    let busy = store.busy.lock().unwrap();
    assert_eq!(app.save_for_session_end(|_| {}), 1, "still being written");
    app.run("app.quit", json!({})).unwrap();
    app.ui.dialog.as_mut().expect("asked about the document").fields.insert("discard".into(), json!(true));
    crate::dialogs::confirm(&mut app).unwrap();
    assert_eq!(app.ui.status, "quit");
    drop(app);
    drop(busy);
    // The copy's thread lets go of the store when it ends.
    let start = Instant::now();
    while Arc::strong_count(&store) > 1 {
        assert!(start.elapsed() < Duration::from_secs(30), "the copy never ended");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(store.list().unwrap().is_empty());
    assert!(next_launch(store).is_empty());
}

/// The timer's copy is on the worker, older than what the end of the session writes: whichever ends
/// last, the newer one stays.
#[test]
fn an_older_copy_never_replaces_the_last_one() {
    let store = Arc::new(Disk::default());
    let shared: background::SharedWriteFn = Arc::new(|_: &str, _: &[u8]| Ok(()));
    let mut app =
        LocalvectorApp::new(Session::new(), Services { recovery_store: Some(store.clone()), write_shared: Some(shared), ..Default::default() });
    new_doc(&mut app, true);
    let recovery_store: Arc<dyn RecoveryStore> = store.clone();
    let (older, _) = localvector_engine::cmd::recovery::jobs(&mut app.session, &recovery_store).unwrap();
    rectangle(&mut app);
    let nodes = app.session.doc().unwrap().doc.node_count();
    app.save_for_session_end(|_| {});
    older[0].write(store.as_ref()).unwrap();
    assert_eq!(copies(store.as_ref()), 1, "one document, one copy");
    drop(app);
    assert_eq!(next_launch(store), [("Untitled-1 [Recovered]".to_string(), nodes)]);
}

#[test]
fn a_panic_in_the_preferences_does_not_lose_the_copies() {
    let store = Arc::new(MemoryStore::default());
    let mut app = app_in(store.clone());
    new_doc(&mut app, true);
    app.save_for_session_end(|_| panic!("a test's"));
    assert_eq!(copies(store.as_ref()), 1);
}

/// Whether the card of an update may close the app now.
fn can_close(app: &mut LocalvectorApp) -> bool {
    app.open_work(&egui::Context::default(), Instant::now()).is_none()
}

/// The card says what holds the update, not that something does.
#[test]
fn the_card_says_what_to_do_first() {
    let says = |app: &mut LocalvectorApp| app.open_work(&egui::Context::default(), Instant::now()).unwrap_or_default();
    let mut app = saved_app(Services::default());
    app.synthetic.push(Event::Text("a".into()));
    assert!(says(&mut app).starts_with("Wait for the work in progress"));
    rectangle(&mut app);
    assert!(says(&mut app).starts_with("Save or close your documents"));
    app.session.begin_interaction("Move").unwrap();
    assert!(says(&mut app).starts_with("Finish what you are editing"));
    app.ui.dialog = Some(Dialog::new("newDocument", json!({})));
    assert!(says(&mut app).starts_with("Answer the open dialog"));
}

/// The card shows the sentence as it gets it: it comes in the person's language.
#[test]
fn the_sentence_of_the_card_is_translated() {
    let mut window = Window::new();
    window.app.run("prefs.set", json!({"key": "interfaceLanguage", "value": "pt-br"})).unwrap();
    window.frame(vec![]);
    let held_by = window.app.open_work(&window.ctx, Instant::now()).unwrap();
    assert!(held_by.starts_with("Salve ou feche"), "{held_by}");
}

/// Spanish speaks to the person as «tú», as the questions around these sentences do.
#[test]
fn the_sentences_of_a_close_say_tu_in_spanish() {
    let says = [
        (UNFINISHED, "cierra."),
        ("Wait for the work in progress to finish first; the update restarts the app.", "Espera "),
        ("Save or close your documents first; the update restarts the app.", "Guarda o cierra "),
        ("Finish what you are editing first; the update restarts the app.", "Termina "),
        ("Answer the open dialog first; the update restarts the app.", "Responde "),
        ("Closing as soon as the work in progress is done.", "Se cerrará "),
    ];
    let spanish = crate::i18n::Lang::from_code("es").unwrap();
    for (sentence, tu) in says {
        let shown = crate::i18n::tr(spanish, sentence);
        assert!(shown.contains(tu), "{shown}");
    }
}

/// An app with a saved document.
fn saved_app(services: Services) -> LocalvectorApp {
    let mut app = LocalvectorApp::new(Session::new(), services);
    new_doc(&mut app, false);
    assert!(can_close(&mut app), "nothing to lose");
    app
}

#[test]
fn an_update_waits_for_everything_a_close_would_lose() {
    type Case = (&'static str, fn(&mut LocalvectorApp));
    let cases: &[Case] = &[
        ("a changed document", rectangle),
        ("a changed document behind another", |app| {
            rectangle(app);
            new_doc(app, false);
        }),
        ("a dialog", |app| app.ui.dialog = Some(Dialog::new("newDocument", json!({})))),
        ("a drag or a preview", |app| app.session.begin_interaction("Move").unwrap()),
        ("a file dialog", |app| {
            // It stays up: the services keep the end that would answer.
            off_the_ui_thread(&mut app.services);
            assert!(app.run("file.open", json!({})).is_err(), "no path for now");
            assert!(app.file_dialog_open());
        }),
        ("input the control channel has yet to give", |app| app.synthetic.push(Event::Text("a".into()))),
    ];
    for (what, open) in cases {
        let mut app = saved_app(Services::default());
        open(&mut app);
        assert!(!can_close(&mut app), "{what}: the update closes over it");
    }
}

#[test]
fn an_update_waits_for_work_in_the_background() {
    let shared: background::SharedWriteFn = Arc::new(|_: &str, _: &[u8]| Ok(()));
    let mut app = saved_app(Services { write_shared: Some(shared), ..Default::default() });
    let (go, wait) = channel::<()>();
    // Saves, exports and prints run there.
    background::run(
        &mut app,
        true,
        "Printing".into(),
        None,
        move |_| {
            // Ends too when the test does.
            let _ = wait.recv();
            Ok(Value::Null)
        },
        |_, r| r,
    )
    .unwrap();
    assert!(!can_close(&mut app));
    go.send(()).unwrap();
    background::wait_all(&mut app);
    assert!(can_close(&mut app));
}

#[test]
fn work_that_never_ends_does_not_hold_an_update_for_good() {
    let (mut progress, start) = (Progress::default(), Instant::now());
    assert!(!progress.moving(String::new(), start));
    assert!(progress.moving("job 1".into(), start));
    assert!(progress.moving("job 1".into(), start + STUCK - Duration::from_secs(1)));
    assert!(!progress.moving("job 1".into(), start + STUCK), "nothing new for {STUCK:?}");
    // It moved after all.
    assert!(progress.moving("job 1, page 2".into(), start + STUCK));
    assert!(progress.moving("job 1, page 2".into(), start + STUCK * 2 - Duration::from_secs(1)));
}

#[test]
fn an_update_waits_for_a_held_button_and_for_text_being_typed() {
    let mut app = saved_app(Services::default());
    let ctx = egui::Context::default();
    let at = Pos2::new(5.0, 5.0);
    let press = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let mut pass = |events: Vec<Event>, field: bool| {
        let mut text = String::from("Sky");
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            if field {
                ui.text_edit_singleline(&mut text).request_focus();
            }
        });
        out.textures_delta.clear();
        app.open_work(&ctx, Instant::now()).is_some()
    };
    assert!(pass(vec![Event::PointerMoved(at), press(true)], false), "a button is down");
    assert!(!pass(vec![press(false)], false), "let go, as on the card's own button");
    assert!(pass(vec![], true), "a field has the keyboard");
}

/// Every kind of key the app takes: tools of one letter, Delete, arrows, Enter, Esc, Tab, chords.
/// With the card up none acts; without it each does, or the test would prove nothing.
#[test]
fn no_key_reaches_the_app_under_the_card() {
    let keys: &[(Key, Modifiers)] = &[
        (Key::P, Modifiers::NONE),
        (Key::T, Modifiers::NONE),
        (Key::M, Modifiers::NONE),
        (Key::F, Modifiers::NONE),
        (Key::Delete, Modifiers::NONE),
        (Key::Backspace, Modifiers::NONE),
        (Key::ArrowRight, Modifiers::NONE),
        (Key::ArrowUp, Modifiers::SHIFT),
        (Key::Enter, Modifiers::NONE),
        (Key::Tab, Modifiers::NONE),
        (Key::Escape, Modifiers::NONE),
        (Key::Z, Modifiers::COMMAND),
        (Key::A, Modifiers::COMMAND | Modifiers::SHIFT),
        (Key::N, Modifiers::COMMAND),
        (Key::W, Modifiers::COMMAND),
        (Key::Num0, Modifiers::COMMAND),
    ];
    let mut idle = vec![];
    for &(key, modifiers) in keys {
        let mut window = Window::new();
        if key == Key::Num0 {
            // A new document already fits the window.
            window.app.views[0].zoom = 1.5;
        }
        if key == Key::Escape {
            // Out of Full Screen Mode with Menu Bar.
            window.app.run("view.screenMode", json!({"mode": 1})).unwrap();
        }
        window.offer();
        let before = window.state();
        window.press(key, modifiers);
        assert_eq!(window.state(), before, "{modifiers:?} {key:?} acted under the card");
        // Esc is the card's LATER.
        updates_ui::step_aside(&mut window.app);
        for _ in 0..3 {
            window.frame(vec![]);
        }
        assert!(!window.card());
        assert_eq!(window.state(), before);
        window.press(key, modifiers);
        if window.state() == before {
            idle.push((key, modifiers));
        }
    }
    assert!(idle.is_empty(), "without the card these do nothing either: {idle:?}");
}

/// Space held is the Hand tool: under the card a drag over the canvas moves nothing.
#[test]
fn space_and_a_drag_do_not_move_the_view_under_the_card() {
    let mut window = Window::new();
    let from = window.app.canvas_rect.unwrap().left_bottom() + egui::vec2(40.0, -40.0);
    let drag = |window: &mut Window| {
        let space = |pressed| Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed, repeat: false, modifiers: Modifiers::NONE };
        let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let to = from + egui::vec2(60.0, 0.0);
        window.frame(vec![Event::PointerMoved(from)]);
        window.frame(vec![space(true)]);
        window.frame(vec![button(from, true)]);
        window.frame(vec![Event::PointerMoved(to)]);
        window.frame(vec![button(to, false)]);
        window.frame(vec![space(false)]);
    };
    window.offer();
    let before = window.state();
    drag(&mut window);
    assert_eq!(window.state(), before);
    updates_ui::step_aside(&mut window.app);
    for _ in 0..3 {
        window.frame(vec![]);
    }
    drag(&mut window);
    assert_ne!(window.state(), before, "without the card it does");
}

/// A key left over from a floating panel's own window was not typed at the card.
#[test]
fn a_key_from_another_window_does_not_press_the_card() {
    let mut window = Window::new();
    window.offer();
    let key = |pressed| Event::Key { key: Key::Escape, physical_key: Some(Key::Escape), pressed, repeat: false, modifiers: Modifiers::NONE };
    window.app.forwarded = vec![key(true), key(false)];
    window.frame(vec![]);
    window.frame(vec![]);
    assert!(window.card(), "its Esc is the panel's");
}

/// A name being typed when the card comes up is taken as a click elsewhere takes it, and the field
/// does not fight the card for the keyboard.
#[test]
fn a_rename_ends_when_the_card_comes_up() {
    let mut window = Window::new();
    let id = window.app.session.active().unwrap().doc.layers[0].id.0;
    window.app.run("window.panel", json!({"panel": "layers"})).unwrap();
    window.frame(vec![]);
    let name = |window: &Window| window.app.session.active().unwrap().doc.layers[0].name.clone().unwrap_or_default();
    window.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("layers-rename"), (id, name(&window))));
    for _ in 0..3 {
        window.frame(vec![]);
    }
    assert!(window.ctx.text_edit_focused(), "the name is being typed");
    window.frame(vec![Event::Text("Sky".into())]);
    window.offer();
    assert!(name(&window).contains("Sky"), "{} lost what was typed", name(&window));
    assert!(!window.ctx.text_edit_focused(), "the field gives the keyboard up");
}

#[test]
fn the_offer_steps_aside_for_a_dialog_of_the_app() {
    let mut window = Window::new();
    window.offer();
    // The taskbar's Close, a client of the control channel: a question of the app's own.
    window.app.run("app.quit", json!({})).unwrap();
    window.frame(vec![]);
    assert_eq!(window.app.ui.dialog.as_ref().map(|d| d.kind.as_str()), Some(crate::unsaved::KIND));
    assert!(!window.card(), "the question would be under the card");
}

/// A check that ends while the app or the system asks something: its offer waits for the answer, and is
/// not lost.
#[test]
fn an_offer_waits_for_the_question_on_the_screen() {
    for system in [false, true] {
        let mut window = Window::new();
        let found = window.check();
        let (dialogs, _) = off_the_ui_thread(&mut window.app.services);
        if system {
            assert!(window.app.run("file.open", json!({})).is_err(), "no path for now");
            assert!(window.app.file_dialog_open());
        } else {
            window.app.ui.dialog = Some(Dialog::new("newDocument", json!({})));
        }
        window.frame(vec![]);
        found.send(()).unwrap();
        // More than the check's thread needs to say so.
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            window.frame(vec![]);
            assert!(!window.card(), "over the question (a file dialog: {system})");
            std::thread::sleep(Duration::from_millis(10));
        }
        if system {
            // Cancelled.
            dialogs.answer(&[]);
        } else {
            window.app.ui.dialog = None;
        }
        let start = Instant::now();
        while !window.card() {
            assert!(start.elapsed() < Duration::from_secs(30), "the offer was lost (a file dialog: {system})");
            window.frame(vec![]);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// An offer already waits for the person to pause when a dialog of the app opens: it goes on waiting, and
/// comes up after the answer.
#[test]
fn an_offer_that_waits_for_a_pause_outlives_a_dialog() {
    let mut window = Window::new();
    let found = window.check();
    found.send(()).unwrap();
    // The keyboard is in use, for more than the check's thread needs to give its answer.
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        window.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        assert!(!window.card(), "over what is being typed");
        std::thread::sleep(Duration::from_millis(10));
    }
    window.app.ui.dialog = Some(Dialog::new("newDocument", json!({})));
    for _ in 0..3 {
        window.frame(vec![]);
    }
    assert!(!window.card(), "over the dialog");
    window.app.ui.dialog = None;
    let start = Instant::now();
    while !window.card() {
        assert!(start.elapsed() < Duration::from_secs(30), "the offer was lost");
        window.frame(vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The card with a check's result, over a file dialog that opens meanwhile: it goes, and is back after the
/// answer.
#[test]
fn the_result_of_a_check_waits_for_the_file_dialog() {
    let mut window = Window::new();
    // The check goes on for the whole test.
    let _found = window.check();
    updates_ui::check(&mut window.app).unwrap();
    let up = |window: &mut Window| {
        for _ in 0..3 {
            window.frame(vec![]);
        }
        crate::widgets::card_open(&window.ctx)
    };
    assert!(up(&mut window), "it says that it is checking");
    let (dialogs, _) = off_the_ui_thread(&mut window.app.services);
    assert!(window.app.run("file.open", json!({})).is_err(), "no path for now");
    assert!(!up(&mut window), "over the file dialog");
    // Cancelled.
    dialogs.answer(&[]);
    assert!(up(&mut window), "the result was lost");
}

/// A dialog that is there from the start holds the offer, not the window's lock: without it the update of
/// another window would take this one for closed.
#[test]
fn the_first_frame_takes_the_update_lock_under_a_dialog_too() {
    let mut window = Window::new();
    window.app.ui.dialog = Some(Dialog::new("newDocument", json!({})));
    let _found = window.check();
    assert!(window.app.is_asking() && window.holds_the_update_lock());
}

const UNFINISHED: &str = "Something is still being edited. Finish or cancel it, then close.";

fn dialog(window: &Window) -> Option<&str> {
    window.app.ui.dialog.as_ref().map(|d| d.kind.as_str())
}

fn saved(window: &mut Window) {
    window.app.session.doc_mut().unwrap().mark_saved();
}

/// The document counts as saved, but a name is still in its field: it is taken first, and then the close
/// has something to ask about.
#[test]
fn a_close_takes_what_is_being_typed_first() {
    let closes: [fn(&mut Window); 2] = [
        |window| assert!(!window.close(), "the window goes with the name"),
        |window| {
            window.app.person_closes(Close::All);
            window.frame(vec![]);
            window.frame(vec![]);
        },
    ];
    for close in closes {
        let mut window = Window::new();
        let id = window.app.session.active().unwrap().doc.layers[0].id.0;
        window.app.run("window.panel", json!({"panel": "layers"})).unwrap();
        window.frame(vec![]);
        window.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("layers-rename"), (id, String::new())));
        for _ in 0..3 {
            window.frame(vec![]);
        }
        assert!(window.ctx.text_edit_focused(), "the name is being typed");
        saved(&mut window);
        window.frame(vec![Event::Text("Sky".into())]);
        close(&mut window);
        assert_eq!(dialog(&window), Some(crate::unsaved::KIND));
        let name = window.app.session.active().unwrap().doc.layers[0].name.clone().unwrap_or_default();
        assert!(name.contains("Sky"), "{name}");
    }
}

/// What was set in a dialog is not in the document yet: it stays up. One just looked at is cancelled.
#[test]
fn a_close_does_not_drop_what_was_set_in_a_dialog() {
    for changed in [true, false] {
        let mut window = Window::new();
        window.app.ui.dialog = Some(Dialog::new("newDocument", json!({})));
        for _ in 0..3 {
            window.frame(vec![]);
        }
        // A hand on the keyboard: from here on what changes is the person's.
        window.press(Key::F20, Modifiers::NONE);
        assert_eq!(dialog(&window), Some("newDocument"));
        if changed {
            window.app.ui.dialog.as_mut().unwrap().fields.insert("name".into(), json!("Poster of mine"));
        }
        assert!(!window.close(), "the rectangle isn't saved either");
        if changed {
            assert_eq!(window.app.ui.dialog.as_ref().map(|d| d.str("name")).as_deref(), Some("Poster of mine"));
            assert_eq!(window.app.ui.status, UNFINISHED);
        } else {
            assert_eq!(dialog(&window), Some(crate::unsaved::KIND));
        }
    }
}

/// Whether the sentence that says why nothing closed is on the screen, over a dialog and its backdrop.
fn says_why(window: &Window) -> bool {
    window.ctx.memory(|m| m.areas().is_visible(&super::notice::area())) && window.drawn.iter().any(|text| text == UNFINISHED)
}

/// The status bar is behind the backdrop, or hidden: a close that is held back looked dead.
#[test]
fn a_close_held_back_says_why_over_the_dialog() {
    let dialogs: [fn(&mut Dialog); 2] = [
        |d| {
            d.fields.insert("name".into(), json!("Poster of mine"));
        },
        // One dialog over another.
        |d| {
            d.fields.insert(crate::dialogs::PARENT.into(), json!({}));
        },
    ];
    for begin in dialogs {
        let mut window = Window::new();
        window.app.ui.status_bar = false;
        window.app.ui.dialog = Some(Dialog::new("newDocument", json!({})));
        for _ in 0..3 {
            window.frame(vec![]);
        }
        window.press(Key::F20, Modifiers::NONE);
        assert!(!says_why(&window), "nobody closed anything");
        begin(window.app.ui.dialog.as_mut().unwrap());
        assert!(!window.close());
        window.frame(vec![]);
        assert_eq!(dialog(&window), Some("newDocument"));
        assert!(says_why(&window), "{:?}", window.drawn);
        // It goes by itself.
        window.app.closing.notice = Some(super::notice::Notice::Unfinished { until: 0.0 });
        window.frame(vec![]);
        window.frame(vec![]);
        assert!(!says_why(&window) && dialog(&window) == Some("newDocument"));
    }
}

/// A window with a saved document whose print ends with what is sent to the channel, or in a few seconds:
/// a close that waited on the window's thread would hang the test.
fn printing(window: &mut Window) -> std::sync::mpsc::Sender<Result<Value, String>> {
    window.app.services.write_shared = Some(Arc::new(|_: &str, _: &[u8]| Ok(())));
    saved(window);
    let (end, ended) = channel();
    let work = move |_: background::Writer| ended.recv_timeout(Duration::from_secs(5)).unwrap_or(Ok(Value::Null));
    background::run(&mut window.app, true, "Printing".into(), None, work, |_, r| r).unwrap();
    end
}

/// Frames until the work in the background has ended, and the close after it.
fn work_ends(window: &mut Window) {
    let start = Instant::now();
    while !window.app.background.jobs.is_empty() && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
        window.frame(vec![]);
    }
    for _ in 0..3 {
        window.frame(vec![]);
    }
}

/// The window lives while a print or an export ends, says that it will close, and then closes.
#[test]
fn a_close_waits_for_the_work_without_freezing_the_window() {
    let mut window = Window::new();
    let end = printing(&mut window);
    window.app.background.jobs[0].hidden = true;
    assert!(!window.close());
    assert_eq!(window.app.background.jobs.len(), 1, "the window's thread waited for it");
    assert!(!window.app.background.jobs[0].hidden, "an export sent to the background shows how far it is again");
    // Past the time a quick save takes.
    for _ in 0..40 {
        window.frame(vec![]);
    }
    let sentence = "Closing as soon as the work in progress is done.";
    assert!(window.drawn.iter().any(|text| text == sentence), "{:?}", window.drawn);
    assert_ne!(window.app.ui.status, "quit");
    end.send(Ok(Value::Null)).unwrap();
    work_ends(&mut window);
    assert_eq!((dialog(&window), window.app.ui.status.as_str()), (None, "quit"));
    assert!(window.close(), "the host closes it, and nothing holds it");
}

/// Meanwhile the person can go on, and what they type is taken before the close asks about it.
#[test]
fn what_is_typed_while_a_close_waits_is_kept() {
    let mut window = Window::new();
    let end = printing(&mut window);
    assert!(!window.close());
    let id = window.app.session.active().unwrap().doc.layers[0].id.0;
    window.app.run("window.panel", json!({"panel": "layers"})).unwrap();
    window.frame(vec![]);
    window.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("layers-rename"), (id, String::new())));
    for _ in 0..4 {
        window.frame(vec![]);
    }
    assert!(window.ctx.text_edit_focused(), "the close took the field away");
    window.frame(vec![Event::Text("Sky".into())]);
    end.send(Ok(Value::Null)).unwrap();
    work_ends(&mut window);
    assert_eq!(dialog(&window), Some(crate::unsaved::KIND));
    let name = window.app.session.active().unwrap().doc.layers[0].name.clone().unwrap_or_default();
    assert!(name.contains("Sky"), "{name}");
}

/// The printer refuses: the window stays, or nobody would know.
#[test]
fn a_close_does_not_go_on_after_the_work_it_waited_for_failed() {
    let mut window = Window::new();
    let end = printing(&mut window);
    assert!(!window.close());
    end.send(Err("no paper".into())).unwrap();
    work_ends(&mut window);
    assert_eq!(window.app.ui.status, "Printing failed: no paper");
    assert_eq!(window.app.session.documents().len(), 1);
}

/// Two commands ask for their options in dialogs of one kind: what the second starts with is no change the
/// person made to the first.
#[test]
fn a_dialog_that_follows_one_of_its_kind_is_as_new() {
    let asks = |command: &str, value: f64| Dialog::new("command", json!({"__command": command, "distance": value}));
    let mut watch = super::DialogWatch::default();
    let mut first = asks("object.path.offsetPath", 10.0);
    watch.note(Some(&first), false);
    watch.note(Some(&first), true);
    first.fields.insert("distance".into(), json!(12.0));
    assert!(watch.changed(&first));
    let mut second = asks("object.move", 3.0);
    assert!(!watch.changed(&second), "before a pass has seen it");
    watch.note(Some(&second), true);
    assert!(!watch.changed(&second));
    second.fields.insert("distance".into(), json!(4.0));
    assert!(watch.changed(&second), "and then it has changes of its own");
}

/// Nothing to ask about: a dialog nobody touched holds no close.
#[test]
fn a_close_with_nothing_begun_goes_on() {
    let mut window = Window::new();
    saved(&mut window);
    window.app.ui.dialog = Some(Dialog::new("newDocument", json!({})));
    for _ in 0..3 {
        window.frame(vec![]);
    }
    window.close();
    assert_eq!((dialog(&window), window.app.ui.status.as_str()), (None, "quit"));
    assert!(window.close(), "the host closes it, and nothing holds it");
}

/// «Close window» on the taskbar: the question comes up at once, not when the person brings the window
/// back to go on working.
#[test]
fn the_close_of_a_minimized_window_asks_at_once() {
    let mut window = Window::new();
    window.minimized = true;
    window.frame(vec![]);
    assert!(!window.close(), "the rectangle isn't saved");
    assert_eq!(dialog(&window), Some(crate::unsaved::KIND));
    assert!(!window.minimized, "the question is where it can be answered");
    // Minimized over the question and closed again: it comes back with it once more.
    window.minimized = true;
    window.frame(vec![]);
    assert!(!window.close());
    assert_eq!((dialog(&window), window.minimized), (Some(crate::unsaved::KIND), false));

    // Nothing to ask: it goes without coming back.
    let mut window = Window::new();
    saved(&mut window);
    window.app.ui.dialog = Some(Dialog::new("newDocument", json!({})));
    for _ in 0..3 {
        window.frame(vec![]);
    }
    window.minimized = true;
    window.frame(vec![]);
    window.close();
    assert_eq!((dialog(&window), window.app.ui.status.as_str(), window.minimized), (None, "quit", true));
}

/// A close from the taskbar draws the minimized window, to which Windows gives next to no size: the panels stay
/// where they were, and the status bar says nothing of the dock's.
#[test]
fn the_close_of_a_minimized_window_leaves_the_panels_as_they_were() {
    let mut window = Window::new();
    let place = |window: &Window| {
        let ui = &window.app.ui;
        let kept = json!([ui.docking, ui.docking_hidden, crate::panel_docking::layout_of(ui)]);
        (kept, window.app.canvas_rect)
    };
    let (before, status) = (place(&window), window.app.ui.status.clone());
    window.minimized = true;
    window.frame(vec![]);
    let mut raw = egui::RawInput::default();
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
    // The close, and the passes after it, in the taskbar for as long as the system leaves it there.
    window.frame_of(raw);
    for _ in 0..3 {
        window.minimized = true;
        window.frame(vec![]);
        assert_eq!(place(&window), before);
        assert_eq!(window.app.ui.status, status);
    }
    assert_eq!(dialog(&window), Some(crate::unsaved::KIND));
    window.minimized = false;
    window.frame(vec![]);
    assert_eq!((place(&window), &window.app.ui.status), (before, &status));
}

#[test]
fn a_close_puts_open_menus_aside() {
    let mut window = Window::new();
    window.app.ui.tools_drawer = true;
    window.app.ui.palette_open = true;
    for _ in 0..3 {
        window.frame(vec![]);
    }
    assert!(!window.close());
    assert!(!window.app.ui.tools_drawer && !window.app.ui.palette_open);
    assert_eq!(dialog(&window), Some(crate::unsaved::KIND));
}

/// Alt+F4 in the middle of a drag: what it draws is not in the document yet.
#[test]
fn a_close_waits_for_the_drag_on_the_canvas() {
    let mut window = Window::new();
    saved(&mut window);
    window.app.select_tool("rectangle");
    let at = |x: f32| Pos2::new(500.0 + x, 400.0 + x);
    let button = |x, pressed| Event::PointerButton { pos: at(x), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    window.frame(vec![Event::PointerMoved(at(0.0))]);
    window.frame(vec![button(0.0, true)]);
    for x in [20.0, 40.0] {
        window.frame(vec![Event::PointerMoved(at(x))]);
    }
    assert!(!window.close());
    assert_eq!((dialog(&window), window.app.ui.status.as_str()), (None, UNFINISHED));
    window.frame(vec![]);
    assert!(says_why(&window));
    window.frame(vec![button(40.0, false)]);
    window.frame(vec![]);
    assert!(!window.close(), "the rectangle it drew isn't saved");
    assert_eq!(dialog(&window), Some(crate::unsaved::KIND));
}

/// The disk refuses the file: the question is back and says why, and nothing closed.
#[test]
fn a_save_that_fails_brings_the_question_back() {
    let mut window = Window::new();
    let refuses = Arc::new(AtomicBool::new(true));
    let disk = refuses.clone();
    let write = move |_: &str, _: &[u8]| if disk.load(Ordering::SeqCst) { Err("the disk is full".to_string()) } else { Ok(()) };
    window.app.services.write = Some(Box::new(write));
    window.app.session.doc_mut().unwrap().path = Some("/docs/Poster.vectorcraft".into());
    assert!(!window.close());
    for _ in 0..2 {
        assert!(crate::dialogs::confirm(&mut window.app).is_err());
        window.frame(vec![]);
        let d = window.app.ui.dialog.as_ref().expect("the question is back");
        assert_eq!(d.kind, crate::unsaved::KIND);
        let reason = d.str("reason");
        assert!(reason.contains("Poster.vectorcraft") && reason.contains("the disk is full"), "{reason}");
        assert!(window.app.ui.told.is_empty(), "said once");
        assert_eq!(window.app.session.documents().len(), 1);
    }
    refuses.store(false, Ordering::SeqCst);
    crate::dialogs::confirm(&mut window.app).unwrap();
    assert_eq!((window.app.session.documents().len(), window.app.ui.status.as_str()), (0, "quit"));
}

/// The card's button, over open work: nothing is installed.
#[test]
fn the_card_is_told_about_open_work() {
    let mut window = Window::new();
    assert!(window.app.open_work(&window.ctx, Instant::now()).is_some(), "the rectangle isn't saved");
    window.app.session.doc_mut().unwrap().mark_saved();
    assert!(window.app.open_work(&window.ctx, Instant::now()).is_none());
}

/// What nobody set holds no close: how a dialog is looked at, and what the app fills in as it opens.
#[test]
fn a_dialog_with_nothing_set_by_the_person_lets_the_close_go_on() {
    for (field, by_hand) in [("tab", true), ("name", false)] {
        let mut window = Window::new();
        window.app.ui.dialog = Some(Dialog::new("newDocument", json!({})));
        for _ in 0..3 {
            window.frame(vec![]);
        }
        if by_hand {
            window.press(Key::F20, Modifiers::NONE);
        }
        window.app.ui.dialog.as_mut().unwrap().fields.insert(field.into(), json!("1"));
        window.frame(vec![]);
        window.close();
        assert_eq!(dialog(&window), Some(crate::unsaved::KIND), "{field}");
    }
}
