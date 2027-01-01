//! The system clipboard's formats through a headless fake service (M4.57): what Copy publishes,
//! what Paste takes from other apps (bitmaps, PDF, text), the Paste menu and keyboard paste.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use localvector_doc::{Node, NodeKind};
use localvector_engine::Session;
use localvector_engine::cmd::clipboard::{BITMAP, Flavour, PDF, PNG, SVG, TEXT};
use localvector_geom::Point;
use localvector_tools::{PointerEvent, PointerKind};
use serde_json::{Value, json};

use crate::{LocalvectorApp, Services, SystemClipboard, background, menus};

/// The fake clipboard's contents: what the app wrote, or what "another app" copied.
#[derive(Default)]
pub(super) struct Board {
    flavours: Vec<Flavour>,
    ours: bool,
    /// How many times the app wrote it.
    writes: usize,
    /// How many times anything replaced or emptied it, which the system says.
    changes: u64,
    /// The system doesn't say.
    unnumbered: bool,
    /// Another app has it open: the app can't write it.
    refuses: bool,
    /// Another app has it open: the app can't read it.
    unreadable: bool,
}

impl Board {
    fn replace(&mut self, flavours: Vec<Flavour>, ours: bool) {
        (self.flavours, self.ours) = (flavours, ours);
        self.changes += 1;
    }
}

struct Fake(Rc<RefCell<Board>>);

impl Fake {
    fn find(&self, mimes: &[&'static str]) -> Option<Flavour> {
        let b = self.0.borrow();
        let matches = |m: &str, f: &Flavour| f.mime == m || (m == BITMAP && f.mime.starts_with("image/") && f.mime != SVG);
        // As the hosts read: an empty text is no text.
        mimes.iter().find_map(|m| b.flavours.iter().find(|f| matches(m, f) && !f.data.is_empty()).cloned())
    }
}

impl SystemClipboard for Fake {
    fn write(&mut self, flavours: &[Flavour]) -> Result<(), String> {
        let mut b = self.0.borrow_mut();
        if b.refuses {
            return Err("another app has it open".into());
        }
        b.replace(flavours.to_vec(), true);
        b.writes += 1;
        Ok(())
    }
    fn holds_ours(&mut self) -> bool {
        self.0.borrow().ours
    }
    fn read(&mut self, mimes: &[&'static str]) -> Result<Option<Flavour>, String> {
        if self.0.borrow().unreadable { Err("another app has it open".into()) } else { Ok(self.find(mimes)) }
    }
    fn has(&mut self, mimes: &[&'static str]) -> bool {
        self.find(mimes).is_some()
    }
    fn stamp(&mut self) -> Option<u64> {
        let b = self.0.borrow();
        (!b.unnumbered).then_some(b.changes)
    }
}

/// An app with a document and a fake system clipboard, the view centred on (250, 180).
pub(super) fn app() -> (LocalvectorApp, Rc<RefCell<Board>>) {
    let board = Rc::new(RefCell::new(Board::default()));
    let services = Services { system_clipboard: Some(Box::new(Fake(board.clone()))), ..Default::default() };
    let mut app = LocalvectorApp::new(Session::new(), services);
    run(&mut app, "file.new", json!({"width": 400, "height": 300}));
    let v = app.view_mut().unwrap();
    (v.center, v.fitted) = (Point::new(250.0, 180.0), true);
    (app, board)
}

/// Another app copies `flavours`.
pub(super) fn copy_elsewhere(board: &Rc<RefCell<Board>>, flavours: Vec<(&'static str, Vec<u8>)>) {
    let flavours = flavours.into_iter().map(|(mime, data)| Flavour { mime, data }).collect();
    board.borrow_mut().replace(flavours, false);
}

pub(super) fn run(app: &mut LocalvectorApp, id: &str, p: Value) -> Value {
    app.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

pub(super) fn copy_rect(app: &mut LocalvectorApp) {
    let id = run(app, "shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 20}))["id"].clone();
    run(app, "paint.setFill", json!({"color": "#ff0000"}));
    run(app, "select.set", json!({"ids": [id]}));
    run(app, "edit.copy", json!({}));
}

fn written(board: &Rc<RefCell<Board>>) -> Vec<&'static str> {
    board.borrow().flavours.iter().map(|f| f.mime).collect()
}

/// The objects the last paste selected.
pub(super) fn pasted(app: &LocalvectorApp) -> Vec<Node> {
    let st = app.session.active().unwrap();
    st.selection.objects.iter().map(|id| st.doc.node(*id).unwrap().clone()).collect()
}

fn count(app: &LocalvectorApp) -> usize {
    app.session.active().unwrap().doc.layers[0].children().unwrap().len()
}

fn undo_steps(app: &LocalvectorApp) -> usize {
    app.session.active().unwrap().history.undo.len()
}

/// An egui `PasteImage` from the host is the signal to read the rich system clipboard: it must
/// paste the bitmap even when no paste chord or text event came with it.
#[test]
fn an_image_only_paste_event_imports_the_system_image_once() {
    let (mut app, board) = app();
    copy_elsewhere(&board, vec![(PNG, blue_png())]);
    frame(&mut app, vec![egui::Event::PasteImage(Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::BLUE)))]);
    frame(&mut app, vec![]);
    assert_eq!(count(&app), 1, "one image object, not zero or two");
    assert!(matches!(pasted(&app)[0].kind, NodeKind::Image { .. }));
}

/// The image-only paste schedules the tick that reads the rich clipboard and remembers the chord
/// held when the image arrived, not the next pass's (possibly stale) modifiers.
#[test]
fn an_image_only_paste_requests_its_tick_and_keeps_the_paste_time_chord() {
    let (mut app, board) = app();
    copy_elsewhere(&board, vec![(PNG, blue_png())]);
    let held = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    let out = frame(
        &mut app,
        vec![egui::Event::ModifiersChanged(held), egui::Event::PasteImage(Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::BLUE)))],
    );
    assert_eq!(app.clipboard_image_request, Some(held), "the paste-time chord is kept");
    let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map_or(std::time::Duration::MAX, |v| v.repaint_delay);
    assert_eq!(delay, std::time::Duration::ZERO, "the request asks for the tick that will consume it");
    // The next pass carries the keyboard's modifiers back as None; the stored chord still picks
    // Paste in Place rather than Paste.
    frame(&mut app, vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
    assert_eq!(app.clipboard_image_request, None, "the one-shot request is consumed");
    assert_eq!(count(&app), 1, "the image pasted once");
}

/// A text paste alongside `PasteImage` takes the text path only: the image signal must not read
/// and paste the clipboard a second time.
#[test]
fn text_and_image_paste_events_paste_once_as_text() {
    let (mut app, board) = app();
    copy_elsewhere(&board, vec![(TEXT, b"Words".to_vec()), (PNG, blue_png())]);
    frame(
        &mut app,
        vec![egui::Event::Paste("Words".into()), egui::Event::PasteImage(Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::BLUE)))],
    );
    frame(&mut app, vec![]);
    assert_eq!(count(&app), 1, "one paste, not text and picture");
    assert!(matches!(pasted(&app)[0].kind, NodeKind::Text(_)), "{:?}", pasted(&app)[0].kind);
}

/// A 4 × 2 px blue PNG.
pub(crate) fn blue_png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 2, image::Rgba([0, 0, 255, 255]));
    let mut png = vec![];
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    png
}

/// One headless frame of app logic (shortcuts too, from the second frame on) delivering `events`,
/// in the test's one context (in a new one the app starts its fonts over).
fn frame(app: &mut LocalvectorApp, events: Vec<egui::Event>) -> egui::FullOutput {
    thread_local! {
        static CTX: egui::Context = egui::Context::default();
    }
    let ctx = CTX.with(Clone::clone);
    let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| app.logic(ui.ctx()));
    out.textures_delta.clear();
    out
}

fn key(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }
}

/// [`app`] with the background worker of a host that writes from any thread, as the desktop app's.
fn app_with_worker() -> (LocalvectorApp, Rc<RefCell<Board>>) {
    let (mut app, board) = app();
    app.services.write_shared = Some(Arc::new(|_: &str, _: &[u8]| Err("no files are written here".into())));
    (app, board)
}

/// [`app_with_worker`], its worker busy with a job labeled `label` (none: another Copy's formats)
/// until the sender is dropped, or for 10 s.
fn app_with_busy_worker(label: &str) -> (LocalvectorApp, Rc<RefCell<Board>>, Sender<()>) {
    let (mut app, board) = app_with_worker();
    let hold = hold_worker(&mut app, label);
    (app, board, hold)
}

/// Start a job labeled `label` that holds the worker until the sender is dropped, or for 10 s.
fn hold_worker(app: &mut LocalvectorApp, label: &str) -> Sender<()> {
    let (hold, held) = channel::<()>();
    let work = move |_: background::Writer| {
        let _ = held.recv_timeout(std::time::Duration::from_secs(10));
        Ok(Value::Null)
    };
    background::run(app, true, label.into(), None, work, |_, r| r).unwrap();
    hold
}

/// One headless frame of the whole window (app logic, then layout), in a context this test thread
/// keeps for these frames; `copy`: text copied through egui in it, as a text field or the Type
/// tool copies.
fn window_frame(app: &mut LocalvectorApp, copy: Option<&str>) {
    thread_local! {
        static CTX: egui::Context = egui::Context::default();
    }
    let ctx = CTX.with(Clone::clone);
    let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 850.0)));
    let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| {
        app.logic(ui.ctx());
        if let Some(text) = copy {
            ui.ctx().copy_text(text.into());
        }
        app.ui(ui);
    });
    out.textures_delta.clear();
}

#[test]
fn copy_publishes_pdf_to_the_service_only_with_the_preference_on() {
    let (mut app, board) = app();
    copy_rect(&mut app);
    assert_eq!(written(&board), [TEXT, SVG, PNG]);
    assert!(String::from_utf8_lossy(&board.borrow().flavours[0].data).contains("<svg"));
    run(&mut app, "prefs.set", json!({"key": "copyAsPdf", "value": true}));
    run(&mut app, "edit.cut", json!({}));
    assert_eq!(written(&board), [TEXT, SVG, PDF, PNG]);
    assert!(board.borrow().flavours[2].data.starts_with(b"%PDF"));
    // Nothing goes through egui's text output when the service is there.
    assert!(app.clipboard_out.is_none());
}

#[test]
fn our_own_copy_pastes_the_lossless_internal_clipboard() {
    let (mut app, board) = app();
    copy_rect(&mut app);
    // As if the clipboard held only the PNG: still ours, so the rectangle comes back as a path.
    board.borrow_mut().flavours.retain(|f| f.mime == PNG);
    run(&mut app, "edit.paste", json!({}));
    assert!(matches!(pasted(&app)[0].kind, NodeKind::Path { .. }));
}

/// Copy returns before the system clipboard's formats are made: the background worker makes them
/// (here after another Copy's) and they are written when it is done. A paste meanwhile takes what
/// was copied, and neither the status bar nor `ui.inspect` shows the work.
#[test]
fn copy_publishes_the_formats_the_worker_makes_and_pastes_meanwhile() {
    let (mut app, board, hold) = app_with_busy_worker("");
    app.status("Ready");
    copy_elsewhere(&board, vec![(TEXT, b"Words another app copied".to_vec())]);
    copy_rect(&mut app);
    assert_eq!(written(&board), [TEXT], "Copy wrote nothing itself");
    assert_eq!(app.ui.status, "Ready");
    let bar = crate::tests_background::status_bar_texts(&mut app);
    assert!(bar.iter().any(|t| t == "Ready") && !bar.iter().any(|t| t.contains('…')), "{bar:?}");
    assert_eq!(crate::control::inspect(&app, &egui::Context::default())["background"], json!([]));
    run(&mut app, "edit.paste", json!({}));
    assert!(matches!(pasted(&app)[0].kind, NodeKind::Path { .. }), "the copied rectangle, not the other app's text");
    drop(hold);
    background::wait_all(&mut app);
    assert_eq!(written(&board), [TEXT, SVG, PNG]);
    assert_eq!(board.borrow().flavours, app.session.clipboard_flavours());
    assert_eq!(app.ui.status, "Ready");
}

/// Two copies made before the worker gets to them: only the later one's formats are made and
/// written, and the earlier one ends without a message.
#[test]
fn a_later_copy_replaces_formats_not_written_yet() {
    let (mut app, board, hold) = app_with_busy_worker("");
    app.status("Ready");
    copy_rect(&mut app);
    let first = app.session.clipboard_flavours();
    let id = run(&mut app, "shape.ellipse", json!({"x": 100, "y": 100, "width": 30, "height": 30}))["id"].clone();
    run(&mut app, "select.set", json!({"ids": [id]}));
    run(&mut app, "edit.cut", json!({}));
    drop(hold);
    background::wait_all(&mut app);
    let b = board.borrow();
    assert_eq!(b.writes, 1);
    assert_eq!(b.flavours, app.session.clipboard_flavours());
    assert_ne!(b.flavours, first);
    assert_eq!(app.ui.status, "Ready");
}

/// While the worker saves (or exports, prints, keeps a recovery copy), Copy makes and writes the
/// formats at once: they don't wait for that work.
#[test]
fn a_copy_while_the_worker_saves_writes_the_formats_at_once() {
    let (mut app, board, hold) = app_with_busy_worker("Saving a.vectorcraft");
    copy_elsewhere(&board, vec![(TEXT, b"Words another app copied".to_vec())]);
    copy_rect(&mut app);
    assert_eq!(written(&board), [TEXT, SVG, PNG]);
    assert_eq!(board.borrow().flavours, app.session.clipboard_flavours());
    assert_eq!(app.background.jobs.len(), 1, "only the save");
    drop(hold);
    background::wait_all(&mut app);
    assert_eq!(board.borrow().writes, 1);
}

/// Copy of an image the renderer can't decode: the PNG leaves it out, and once the formats are
/// written the status bar shows the PNG's note, made at once or on the worker.
#[test]
fn copy_says_in_the_status_bar_when_an_image_could_not_be_decoded() {
    const WARNING: &str = "an image couldn't be decoded and is missing from the picture";
    // A PNG whose header reads but whose pixel data is cut short.
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(64, 32, image::Rgba([200, 30, 30, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    for worker in [false, true] {
        let (mut app, board) = if worker { app_with_worker() } else { app() };
        app.status("Ready");
        copy_rect(&mut app);
        background::wait_all(&mut app);
        assert_eq!(app.ui.status, "Ready", "worker {worker}: no note");
        localvector_testkit::fixtures::place_cut_png(&mut app.session, &png, json!({}));
        app.status("Ready");
        run(&mut app, "edit.copy", json!({}));
        background::wait_all(&mut app);
        assert_eq!(written(&board), [TEXT, SVG, PNG], "worker {worker}");
        assert_eq!(app.ui.status, WARNING, "worker {worker}");
    }
}

/// Text copied in a field or with the Type tool after Copy, before the formats are written: they
/// are not written, the system clipboard keeps the text, and Paste takes it.
#[test]
fn text_copied_before_the_formats_are_written_stays_on_the_clipboard() {
    let (mut app, board, hold) = app_with_busy_worker("");
    window_frame(&mut app, None);
    window_frame(&mut app, None);
    copy_rect(&mut app);
    window_frame(&mut app, Some("Words copied in a field"));
    // What the host puts on the system clipboard for that copy.
    copy_elsewhere(&board, vec![(TEXT, b"Words copied in a field".to_vec())]);
    drop(hold);
    background::wait_all(&mut app);
    assert_eq!(board.borrow().writes, 0);
    run(&mut app, "edit.paste", json!({}));
    let NodeKind::Text(t) = &pasted(&app)[0].kind else { panic!("not type: {:?}", pasted(&app)[0].kind) };
    assert_eq!(t.plain_text(), "Words copied in a field");
}

/// The Edit menu's Paste into a text field after Copy of type, before the formats are written: it
/// waits for them, not for a save started after them, and pastes the type's text, not what
/// another app copied before.
#[test]
fn the_menus_paste_into_a_field_waits_for_the_formats() {
    let (mut app, board) = app_with_worker();
    let t = run(&mut app, "text.create", json!({"x": 20, "y": 250, "text": "Words"}))["id"].clone();
    run(&mut app, "select.set", json!({"ids": [t]}));
    copy_elsewhere(&board, vec![(TEXT, b"Words another app copied".to_vec())]);
    run(&mut app, "edit.copy", json!({}));
    let hold = hold_worker(&mut app, "Saving a.vectorcraft");
    // A text field with the keyboard; in the second frame Paste is chosen from the menu.
    let (ctx, id, mut field) = (egui::Context::default(), egui::Id::unique("field"), String::new());
    for paste in [false, true] {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            if paste {
                menus::invoke_from_system_menu(&mut app, ui.ctx(), "edit.paste", json!({}));
            }
            ui.add(egui::TextEdit::singleline(&mut field).id(id)).request_focus();
        });
        out.textures_delta.clear();
    }
    assert_eq!(field, "Words");
    assert_eq!(app.background.jobs.len(), 1, "the save is still running");
    drop(hold);
    background::wait_all(&mut app);
}

/// A paste chord into type being edited, before the formats are written: the formats are written
/// first, and the paste pastes their text once whether the host read another app's text for it or
/// found nothing, also when they were written between the host's look and the frame; with no text
/// in the formats (Include SVG Code off, a rectangle) it pastes nothing.
#[test]
fn a_paste_chord_into_type_waits_for_the_formats() {
    let (mut app, board) = app_with_worker();
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    let texts = |app: &LocalvectorApp| -> Vec<String> {
        let layer = &app.session.active().unwrap().doc.layers[0];
        layer.children().unwrap().iter().filter_map(|n| if let NodeKind::Text(t) = &n.kind { Some(t.plain_text()) } else { None }).collect()
    };
    // The Paste event comes alone when the host found text, and the chord's key when it found nothing.
    let read = || vec![egui::Event::Paste("Words another app copied".into())];
    let none = || vec![key(egui::Key::V, true, egui::Modifiers::COMMAND), key(egui::Key::V, false, egui::Modifiers::COMMAND)];
    let paste_into_new_type = |app: &mut LocalvectorApp, y: f64, frames: Vec<Vec<egui::Event>>| {
        app.select_tool("type");
        let view = app.view_info();
        for kind in [PointerKind::Down, PointerKind::Up] {
            app.session.pointer(&PointerEvent::new(kind, 100.0, y), view).unwrap();
        }
        assert!(app.session.tool_wants_text());
        for events in frames {
            frame(app, events);
        }
        app.select_tool("selection");
    };
    let t = run(&mut app, "text.create", json!({"x": 20, "y": 250, "text": "Words"}))["id"].clone();
    run(&mut app, "select.set", json!({"ids": [t]}));
    copy_elsewhere(&board, vec![(TEXT, b"Words another app copied".to_vec())]);
    run(&mut app, "edit.copy", json!({}));
    paste_into_new_type(&mut app, 100.0, vec![read()]);
    assert_eq!(texts(&app), ["Words", "Words"], "the host read another app's text");
    run(&mut app, "select.set", json!({"ids": [t]}));
    copy_elsewhere(&board, vec![]);
    run(&mut app, "edit.copy", json!({}));
    paste_into_new_type(&mut app, 130.0, vec![none()]);
    assert_eq!(texts(&app), ["Words", "Words", "Words"], "the host found nothing");
    // The host looks before the formats are written (and finds nothing), and its key is seen in the
    // frame after the one that writes them.
    run(&mut app, "select.set", json!({"ids": [t]}));
    copy_elsewhere(&board, vec![]);
    run(&mut app, "edit.copy", json!({}));
    paste_into_new_type(&mut app, 190.0, vec![vec![], none()]);
    assert_eq!(texts(&app), ["Words", "Words", "Words", "Words"], "written since the host looked");
    run(&mut app, "prefs.set", json!({"key": "copyAsSvg", "value": false}));
    copy_elsewhere(&board, vec![(TEXT, b"Words another app copied".to_vec())]);
    copy_rect(&mut app);
    paste_into_new_type(&mut app, 160.0, vec![read()]);
    assert_eq!(written(&board), [PNG]);
    assert!(!texts(&app).iter().any(|t| t.contains("another app")), "{:?}", texts(&app));
}

/// A paste key on the canvas before the formats are written pastes the internal clipboard at once,
/// without waiting for them.
#[test]
fn a_paste_key_on_the_canvas_does_not_wait_for_the_formats() {
    let (mut app, board, hold) = app_with_busy_worker("");
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    copy_elsewhere(&board, vec![(TEXT, b"Words another app copied".to_vec())]);
    copy_rect(&mut app);
    frame(&mut app, vec![egui::Event::Paste("Words another app copied".into())]);
    assert!(matches!(pasted(&app)[0].kind, NodeKind::Path { .. }), "the copied rectangle");
    assert_eq!(written(&board), [TEXT], "the formats are not written yet");
    drop(hold);
    background::wait_all(&mut app);
}

/// The formats the worker makes from its copy of the clipboard are the ones the session makes,
/// byte for byte: a rectangle; a group with a gradient, a drop shadow and 50% opacity; an
/// embedded image; type alone (its text); and everything with On Copy: PDF.
#[test]
fn the_worker_makes_the_formats_the_session_makes() {
    let (mut app, board) = app_with_worker();
    // Copy the selection, then compare the formats the worker wrote with the session's. A PDF is
    // dated to the second it is made in, so when formats with a PDF differ and the clock has moved
    // to another second since the Copy, they are compared again after another Copy.
    let check = |app: &mut LocalvectorApp, what: &str, mimes: &[&str]| {
        for _ in 0..100 {
            let second = localvector_doc::metadata::output_time();
            run(app, "edit.copy", json!({}));
            assert_eq!(app.background.jobs.len(), 1, "{what}: made on the worker");
            background::wait_all(app);
            assert_eq!(written(&board), mimes, "{what}");
            let session = app.session.clipboard_flavours();
            let dated = mimes.contains(&PDF) && localvector_doc::metadata::output_time() != second;
            if board.borrow().flavours == session || !dated {
                assert_eq!(board.borrow().flavours, session, "{what}");
                return;
            }
        }
        panic!("{what}: the clock moved to another second during each of 100 copies");
    };
    let r = run(&mut app, "shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 20}))["id"].clone();
    run(&mut app, "paint.setFill", json!({"color": "#ff0000"}));
    run(&mut app, "select.set", json!({"ids": [r]}));
    check(&mut app, "a rectangle", &[TEXT, SVG, PNG]);
    let e = run(&mut app, "shape.ellipse", json!({"x": 60, "y": 60, "width": 80, "height": 50}))["id"].clone();
    run(&mut app, "paint.setFill", json!({"gradient": {"kind": "linear"}}));
    let s = run(&mut app, "shape.star", json!({"cx": 200, "cy": 100, "radius1": 40, "radius2": 20}))["id"].clone();
    run(&mut app, "select.set", json!({"ids": [e, s]}));
    run(&mut app, "object.group", json!({}));
    run(&mut app, "effect.apply", json!({"effect": "stylize.dropShadow", "params": {"x": 3}}));
    run(&mut app, "object.setProps", json!({"opacity": 50}));
    check(&mut app, "a group", &[TEXT, SVG, PNG]);
    run(&mut app, "clipboard.importImage", json!({"dataBase64": localvector_format::base64_encode(&blue_png())}));
    run(&mut app, "edit.paste", json!({}));
    check(&mut app, "an embedded image", &[TEXT, SVG, PNG]);
    let t = run(&mut app, "text.create", json!({"x": 20, "y": 250, "text": "Words"}))["id"].clone();
    run(&mut app, "select.set", json!({"ids": [t]}));
    check(&mut app, "type alone", &[TEXT, SVG, PNG]);
    assert_eq!(board.borrow().flavours[0].data, b"Words");
    run(&mut app, "prefs.set", json!({"key": "copyAsPdf", "value": true}));
    run(&mut app, "select.all", json!({}));
    check(&mut app, "everything, with On Copy: PDF", &[TEXT, SVG, PDF, PNG]);
}

#[test]
fn a_bitmap_from_another_app_pastes_as_an_embedded_image_at_the_view_centre() {
    let (mut app, board) = app();
    copy_rect(&mut app);
    copy_elsewhere(&board, vec![(PNG, blue_png())]);
    run(&mut app, "edit.paste", json!({}));
    let n = &pasted(&app)[0];
    let NodeKind::Image(im) = &n.kind else { panic!("not an image: {:?}", n.kind) };
    assert!(im.link.is_none() && (im.width, im.height) == (4, 2));
    let b = n.geometric_bounds().unwrap();
    assert!((b.center() - Point::new(250.0, 180.0)).hypot() < 1e-6, "{b:?}");
}

#[test]
fn text_from_another_app_pastes_as_point_text_and_svg_text_as_art() {
    let (mut app, board) = app();
    // Word processors offer a picture of the text too: the text wins.
    copy_elsewhere(&board, vec![(TEXT, b"Pasted words".to_vec()), (PNG, blue_png())]);
    run(&mut app, "edit.paste", json!({}));
    let NodeKind::Text(t) = &pasted(&app)[0].kind else { panic!("not type") };
    assert_eq!(t.plain_text(), "Pasted words");
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"><circle cx="5" cy="5" r="5"/><circle cx="20" cy="5" r="5"/></svg>"##;
    copy_elsewhere(&board, vec![(TEXT, svg.as_bytes().to_vec())]);
    run(&mut app, "edit.paste", json!({}));
    assert_eq!(pasted(&app).len(), 2);
    assert!(pasted(&app).iter().all(|n| matches!(n.kind, NodeKind::Path { .. })));
    // Blank text beside a picture is the picture. Text alone that can't be pasted adds nothing.
    copy_elsewhere(&board, vec![(TEXT, b"  \r\n".to_vec()), (PNG, blue_png())]);
    run(&mut app, "edit.paste", json!({}));
    assert!(matches!(pasted(&app)[0].kind, NodeKind::Image(_)), "blank text yields the picture");
    let before = count(&app);
    copy_elsewhere(&board, vec![(TEXT, b"  \r\n".to_vec())]);
    assert!(app.run("edit.paste", json!({})).is_err());
    assert!(app.ui.status.starts_with("Couldn't paste"), "{}", app.ui.status);
    assert_eq!(count(&app), before);
}

/// A browser's Copy Image: the picture with its address as text (and HTML, which Paste doesn't
/// read), or its markup as text. The picture is pasted; an address alone pastes as text, nothing
/// is fetched (#597, #1089).
#[test]
fn an_image_copied_in_a_browser_pastes_as_the_picture_not_its_address() {
    let (mut app, board) = app();
    let url = b"https://example.com/images/cat.png".to_vec();
    copy_elsewhere(&board, vec![(TEXT, url.clone()), ("text/html", b"<img src=\"https://example.com/images/cat.png\">".to_vec()), (PNG, blue_png())]);
    run(&mut app, "edit.paste", json!({}));
    let NodeKind::Image(im) = &pasted(&app)[0].kind else { panic!("not an image: {:?}", pasted(&app)[0].kind) };
    assert!(im.link.is_none() && (im.width, im.height) == (4, 2));
    // Some browsers (on Linux) put the image's markup there as its text: the picture still (#1089).
    let markup = br#"<img src="https://example.com/images/cat.png" jsaction="" class="sFlh5c" style="max-width: 351px" alt="">"#.to_vec();
    copy_elsewhere(&board, vec![(TEXT, markup), (PNG, blue_png())]);
    run(&mut app, "edit.paste", json!({}));
    assert!(matches!(pasted(&app)[0].kind, NodeKind::Image(_)), "{:?}", pasted(&app)[0].kind);
    copy_elsewhere(&board, vec![(TEXT, url)]);
    run(&mut app, "edit.paste", json!({}));
    let NodeKind::Text(t) = &pasted(&app)[0].kind else { panic!("not type") };
    assert_eq!(t.plain_text(), "https://example.com/images/cat.png");
}

#[test]
fn a_pdf_from_another_app_pastes_as_vectors_ahead_of_its_bitmap() {
    let (mut app, board) = app();
    let mut other = Session::new();
    other.execute("file.new", &json!({"width": 100, "height": 100})).unwrap();
    let id = other.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 30, "height": 30})).unwrap()["id"].clone();
    other.execute("select.set", &json!({"ids": [id]})).unwrap();
    other.execute("edit.copy", &json!({})).unwrap();
    let (pdf, _) = other.clipboard_pdf().unwrap().unwrap();
    copy_elsewhere(&board, vec![(PNG, blue_png()), (PDF, pdf)]);
    run(&mut app, "edit.paste", json!({}));
    let p = pasted(&app);
    assert!(!p.is_empty() && p.iter().all(|n| !matches!(n.kind, NodeKind::Image(_))), "{p:?}");
}

#[test]
fn a_bitmap_on_the_system_clipboard_enables_paste() {
    let (mut app, board) = app();
    copy_elsewhere(&board, vec![(PNG, blue_png())]);
    assert!(!menus::enabled(&app, "edit.paste"), "not looked at before a frame");
    frame(&mut app, vec![]);
    assert!(menus::enabled(&app, "edit.paste") && menus::enabled(&app, "edit.pasteInPlace"));
    menus::invoke(&mut app, "edit.paste", json!({}));
    assert!(matches!(pasted(&app)[0].kind, NodeKind::Image(_)));
}

/// What the keyboard sends for Cmd+V, held for three repeats, as egui's window integration reports
/// it: one frame of events each. `seen`: what that integration reads for it. An image file copied in
/// a file manager is a picture to the app, which reads the file, and nothing to the integration.
fn held_paste(seen: &Seen) -> Vec<Vec<egui::Event>> {
    let (v, cmd) = (egui::Key::V, egui::Modifiers::COMMAND);
    let mut frames = vec![vec![egui::Event::ModifiersChanged(cmd)]];
    match seen {
        // Each repeat reads the text again, and the release is not reported.
        Seen::Text(text) => frames.extend((0..4).map(|_| vec![egui::Event::Paste((*text).into())])),
        Seen::Picture => {
            frames.push(vec![egui::Event::PasteImage(Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::BLUE)))]);
            frames.extend([vec![], vec![], vec![]]);
        }
        // egui marks the repeats itself, whatever the event says.
        Seen::Nothing => {
            frames.extend((0..4).map(|_| vec![key(v, true, cmd)]));
            frames.push(vec![key(v, false, cmd)]);
        }
    }
    frames.push(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
    // A picture is pasted by the frame after the one that saw it.
    frames.push(vec![]);
    frames
}

/// What egui's window integration finds on the clipboard for a paste chord.
enum Seen {
    Text(&'static str),
    Picture,
    Nothing,
}

/// Holds Cmd+V ([`held_paste`]) → how many objects it added.
fn hold(app: &mut LocalvectorApp, seen: &Seen) -> usize {
    let before = count(app);
    for events in held_paste(seen) {
        frame(app, events);
    }
    count(app) - before
}

/// Cmd+V on the canvas with the key held, by what the clipboard holds: another app's picture, an
/// image file and the app's own copy without text are pasted once, and nothing at all is pasted from
/// an empty clipboard, which the status bar says.
#[test]
fn a_held_paste_chord_pastes_once_what_is_not_text() {
    for (what, seen) in [("a picture", Seen::Picture), ("an image file", Seen::Nothing)] {
        let (mut app, board) = app();
        frame(&mut app, vec![]);
        copy_elsewhere(&board, vec![(PNG, blue_png())]);
        assert_eq!(hold(&mut app, &seen), 1, "{what}");
        assert!(matches!(pasted(&app)[0].kind, NodeKind::Image(_)), "{what}");
    }
    // The app's own copy, with no text on the clipboard (Include SVG Code off): the picture of it is
    // what the integration sees, and the lossless copy is what is pasted.
    let (mut app, board) = app();
    frame(&mut app, vec![]);
    run(&mut app, "prefs.set", json!({"key": "copyAsSvg", "value": false}));
    copy_rect(&mut app);
    assert_eq!(written(&board), [PNG]);
    assert_eq!(hold(&mut app, &Seen::Picture), 1);
    assert!(matches!(pasted(&app)[0].kind, NodeKind::Path { .. }), "the rectangle, not its picture");
    // Nothing on the clipboard, nor ever copied in the app.
    let (mut app, _) = super::sysclip::app();
    frame(&mut app, vec![]);
    assert_eq!(hold(&mut app, &Seen::Nothing), 0);
    assert_eq!(app.ui.status, NOTHING_TO_PASTE);
}

/// One press of Cmd+V that comes as its key pastes once, in one undo step: from the keyboard and from
/// the input `ui.key` and the native menu make of the chord.
#[test]
fn a_paste_chord_that_comes_as_its_key_pastes_once() {
    let (v, cmd) = (egui::Key::V, egui::Modifiers::COMMAND);
    let typed = vec![key(v, true, cmd), key(v, false, cmd)];
    let sent = crate::native_menu::key_events(egui::KeyboardShortcut::new(cmd, v), || None);
    for (what, events) in [("typed", typed), ("sent", sent)] {
        let (mut app, board) = app();
        frame(&mut app, vec![]);
        copy_elsewhere(&board, vec![(PNG, blue_png())]);
        let steps = undo_steps(&app);
        frame(&mut app, events);
        frame(&mut app, vec![]);
        assert_eq!((count(&app), undo_steps(&app) - steps), (1, 1), "{what}");
    }
}

/// Cmd+V pressed twice before one slow frame is two pastes, each its own undo step; the repeats of a held
/// press are none. A press that found text then is one too, beside one that came as its key.
#[test]
fn each_press_in_a_frame_is_a_paste() {
    let (v, cmd) = (egui::Key::V, egui::Modifiers::COMMAND);
    let (down, up) = (|| key(v, true, cmd), || key(v, false, cmd));
    for (what, events, pastes) in [
        ("two presses", vec![down(), up(), down(), up()], 2),
        ("a press held", vec![down(), down(), down(), up()], 1),
        ("a press that found text after one that did not", vec![down(), up(), egui::Event::Paste("words".into())], 2),
    ] {
        let (mut app, board) = app();
        frame(&mut app, vec![]);
        copy_elsewhere(&board, vec![(PNG, blue_png())]);
        let steps = undo_steps(&app);
        frame(&mut app, events);
        frame(&mut app, vec![]);
        assert_eq!((count(&app), undo_steps(&app) - steps), (pastes, pastes), "{what}");
    }
}

/// A browser reports the chord's key beside the Paste or PasteImage event of what the clipboard holds:
/// one paste. Its key alone, with no service to read the clipboard, pastes the app's copy once.
#[test]
fn a_paste_event_beside_its_key_pastes_once() {
    let (v, cmd) = (egui::Key::V, egui::Modifiers::COMMAND);
    let picture = || egui::Event::PasteImage(Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::BLUE)));
    let svg = || egui::Event::Paste(r#"<svg xmlns="http://www.w3.org/2000/svg"><circle cx="5" cy="5" r="5"/></svg>"#.into());
    for held in [cmd, cmd | egui::Modifiers::SHIFT] {
        for (what, event) in [("art as text", Some(svg())), ("a picture", Some(picture())), ("the key alone", None)] {
            let mut app = LocalvectorApp::new(Session::new(), Default::default());
            run(&mut app, "file.new", json!({"width": 400, "height": 300}));
            frame(&mut app, vec![]);
            copy_rect(&mut app);
            let steps = undo_steps(&app);
            let mut events = vec![egui::Event::ModifiersChanged(held), key(v, true, held)];
            events.extend(event);
            frame(&mut app, events);
            frame(&mut app, vec![key(v, false, held), egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
            assert_eq!((count(&app), undo_steps(&app) - steps), (2, 1), "{what}, Shift held: {}", held.shift);
        }
    }
}

/// Text on the clipboard comes as one Paste event, which pastes once. Nothing tells the repeats of a
/// held chord from new presses there, so each pastes, as in the text fields.
#[test]
fn a_paste_event_pastes_once() {
    let (mut app, board) = app();
    frame(&mut app, vec![]);
    copy_elsewhere(&board, vec![(TEXT, b"words".to_vec())]);
    frame(&mut app, vec![egui::Event::Paste("words".into())]);
    frame(&mut app, vec![]);
    assert_eq!(count(&app), 1);
    assert_eq!(hold(&mut app, &Seen::Text("words")), 4, "the press and its three repeats");
}

const NOTHING_TO_PASTE: &str = "Couldn't paste from the clipboard: the clipboard has nothing that can be pasted";
const NOT_READ: &str = "Couldn't paste from the clipboard: the clipboard couldn't be read";

/// The formats another app puts on the clipboard, with their bytes.
type Flavours = Vec<(&'static str, Vec<u8>)>;

/// What the clipboard holds once it was emptied, or holds only what Paste can't take.
fn nothing_to_take() -> [(&'static str, Flavours); 4] {
    [
        ("emptied", vec![]),
        ("cleared with an empty text", vec![(TEXT, vec![])]),
        ("blank text", vec![(TEXT, b" \r\n".to_vec())]),
        ("a file that is no art", vec![("text/uri-list", b"file:///notes.txt".to_vec())]),
    ]
}

/// What was copied in the app, or pasted from another app, is not pasted again once the clipboard
/// was emptied or holds only what Paste can't take: a password manager clears it with an empty
/// text, a file that is no art was copied. The status bar says so, and a new copy pastes again.
#[test]
fn a_copy_older_than_what_the_clipboard_holds_is_not_pasted() {
    for unnumbered in [false, true] {
        for (what, flavours) in &nothing_to_take() {
            for from in ["the app", "another app"] {
                let (mut app, board) = app();
                board.borrow_mut().unnumbered = unnumbered;
                frame(&mut app, vec![]);
                copy_rect(&mut app);
                if from == "another app" {
                    copy_elsewhere(&board, vec![(PNG, blue_png())]);
                }
                let case = format!("{what}, copied in {from}, unnumbered: {unnumbered}");
                run(&mut app, "edit.paste", json!({}));
                assert_eq!(count(&app), 2, "{case}: pasted while the clipboard holds it");
                copy_elsewhere(&board, flavours.clone());
                app.status("Ready");
                assert_eq!(hold(&mut app, &Seen::Nothing), 0, "{case}");
                assert_eq!(app.ui.status, NOTHING_TO_PASTE, "{case}");
                // The menus' Paste too.
                app.status("Ready");
                menus::invoke(&mut app, "edit.paste", json!({}));
                assert_eq!((count(&app), app.ui.status.as_str()), (2, NOTHING_TO_PASTE), "{case}");
                run(&mut app, "edit.copy", json!({}));
                run(&mut app, "edit.paste", json!({}));
                assert_eq!(count(&app), 3, "{case}: copied again");
            }
        }
    }
}

/// Art that was cut is nowhere but on the app's own clipboard: it is still pasted once the system's was
/// emptied or holds only what Paste can't take, and the status bar says that it is the art cut earlier.
/// Pasted once, it is a copy like another.
#[test]
fn art_cut_and_not_pasted_yet_is_pasted_when_the_clipboard_has_nothing() {
    const EARLIER_CUT: &str = "Nothing on the clipboard can be pasted, so the art cut earlier was pasted";
    for unnumbered in [false, true] {
        for (what, flavours) in &nothing_to_take() {
            for pasted_before in [false, true] {
                let case = format!("{what}, unnumbered: {unnumbered}, pasted before: {pasted_before}");
                let (mut app, board) = app();
                board.borrow_mut().unnumbered = unnumbered;
                frame(&mut app, vec![]);
                copy_rect(&mut app);
                run(&mut app, "edit.cut", json!({}));
                assert_eq!(count(&app), 0, "{case}");
                if pasted_before {
                    run(&mut app, "edit.paste", json!({}));
                }
                let before = count(&app);
                copy_elsewhere(&board, flavours.clone());
                app.status("Ready");
                let (added, says) = if pasted_before { (0, NOTHING_TO_PASTE) } else { (1, EARLIER_CUT) };
                assert_eq!(hold(&mut app, &Seen::Nothing), added, "{case}");
                assert_eq!(app.ui.status, says, "{case}");
                assert!(matches!(pasted(&app)[0].kind, NodeKind::Path { .. }), "{case}");
                // Once back in the document, it is not pasted again.
                app.status("Ready");
                menus::invoke(&mut app, "edit.paste", json!({}));
                assert_eq!((count(&app), app.ui.status.as_str()), (before + added, NOTHING_TO_PASTE), "{case}");
            }
        }
    }
}

/// Text copied in a field drops the formats of the app's copy, which the clipboard never held: that
/// copy is older than the text, also once the text is cleared.
#[test]
fn a_copy_the_clipboard_never_held_is_old_once_something_else_was_copied() {
    let (mut app, board, hold) = app_with_busy_worker("");
    window_frame(&mut app, None);
    window_frame(&mut app, None);
    copy_rect(&mut app);
    window_frame(&mut app, Some("a password"));
    copy_elsewhere(&board, vec![(TEXT, b"a password".to_vec())]);
    drop(hold);
    background::wait_all(&mut app);
    copy_elsewhere(&board, vec![]);
    assert_eq!(app.run("edit.paste", json!({})), Err(NOTHING_TO_PASTE.to_string()));
    assert_eq!(count(&app), 1);
}

/// The internal copy is still the last one, and pastes, where the clipboard didn't take it, and
/// when something was put on the internal clipboard alone after the system's was emptied.
#[test]
fn a_copy_that_is_still_the_last_pastes_without_the_clipboard() {
    for unnumbered in [false, true] {
        let (mut app, board) = app();
        board.borrow_mut().unnumbered = unnumbered;
        board.borrow_mut().refuses = true;
        copy_rect(&mut app);
        assert!(app.ui.status.starts_with("Couldn't copy to the system clipboard"), "{}", app.ui.status);
        run(&mut app, "edit.paste", json!({}));
        assert_eq!(count(&app), 2, "unnumbered: {unnumbered}: the clipboard was not written");
        let (mut app, board) = super::sysclip::app();
        board.borrow_mut().unnumbered = unnumbered;
        copy_rect(&mut app);
        copy_elsewhere(&board, vec![]);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><circle cx="5" cy="5" r="5"/></svg>"#;
        run(&mut app, "clipboard.importSvg", json!({ "svg": svg }));
        run(&mut app, "edit.paste", json!({}));
        assert_eq!(count(&app), 2, "unnumbered: {unnumbered}: a script's import is pasted");
    }
}

/// A clipboard that can't be read is not said to be empty. Once its number tells that something else was
/// copied, the app's copy is not pasted in its place. Where it keeps no number, that copy is pasted, and
/// the status bar says that it is an earlier one; so is art that was cut and not pasted yet.
#[test]
fn a_clipboard_that_cant_be_read_is_not_an_empty_one() {
    const EARLIER_COPY: &str = "The clipboard couldn't be read, so an earlier copy was pasted";
    for unnumbered in [false, true] {
        let case = format!("unnumbered: {unnumbered}");
        let (mut app, board) = app();
        board.borrow_mut().unnumbered = unnumbered;
        frame(&mut app, vec![]);
        board.borrow_mut().unreadable = true;
        assert_eq!(hold(&mut app, &Seen::Nothing), 0, "{case}");
        assert_eq!(app.ui.status, NOT_READ, "{case}: nothing copied in the app");
        copy_rect(&mut app);
        copy_elsewhere(&board, vec![(TEXT, b"words".to_vec())]);
        app.status("Ready");
        let (added, says) = if unnumbered { (1, EARLIER_COPY) } else { (0, NOT_READ) };
        assert_eq!(hold(&mut app, &Seen::Nothing), added, "{case}");
        assert!(matches!(pasted(&app)[0].kind, NodeKind::Path { .. }), "{case}");
        assert_eq!(app.ui.status, says, "{case}");
        // The same after a Cut.
        run(&mut app, "edit.cut", json!({}));
        copy_elsewhere(&board, vec![(TEXT, b"words".to_vec())]);
        app.status("Ready");
        assert_eq!(hold(&mut app, &Seen::Nothing), 1, "{case}: cut");
        assert!(matches!(pasted(&app)[0].kind, NodeKind::Path { .. }), "{case}: cut");
        assert_eq!(app.ui.status, EARLIER_COPY, "{case}: cut");
        // Read again, it is what is pasted.
        board.borrow_mut().unreadable = false;
        run(&mut app, "edit.paste", json!({}));
        assert!(matches!(pasted(&app)[0].kind, NodeKind::Text(_)), "{case}");
    }
    // Nothing was copied since the app's last copy, or since the paste of another app's: no word of it.
    for from in ["the app", "another app"] {
        let (mut app, board) = app();
        board.borrow_mut().refuses = from == "the app";
        copy_rect(&mut app);
        if from == "another app" {
            copy_elsewhere(&board, vec![(PNG, blue_png())]);
            run(&mut app, "edit.paste", json!({}));
        }
        let before = count(&app);
        board.borrow_mut().unreadable = true;
        app.status("Ready");
        run(&mut app, "edit.paste", json!({}));
        assert_eq!((count(&app), app.ui.status.as_str()), (before + 1, "Ready"), "copied in {from}");
    }
}

/// Paste into type takes the text the clipboard holds now, from the menus as from the keys: the
/// Type tool's own last copy only until that copy reaches the clipboard, and nothing once it was
/// emptied.
#[test]
fn a_paste_into_type_takes_what_the_clipboard_holds_now() {
    let _guard = super::clipboard::TEST_CLIP_LOCK.lock().unwrap();
    let (mut app, board) = app();
    for _ in 0..2 {
        frame(&mut app, vec![]);
    }
    let id = run(&mut app, "text.create", json!({"x": 20, "y": 40, "text": "Old words"}))["id"].as_u64().unwrap();
    let text = |app: &LocalvectorApp| match &app.session.active().unwrap().doc.node(localvector_doc::NodeId(id)).unwrap().kind {
        NodeKind::Text(t) => t.plain_text(),
        other => panic!("not type: {other:?}"),
    };
    let menu = |app: &mut LocalvectorApp, id: &str| assert_eq!(crate::panels::character::intercept_text_command(app, id), Some(Ok(Value::Null)));
    app.select_tool("type");
    app.session.set_tool_option("textSelection", &json!({"id": id, "start": 0, "end": 3}));
    menu(&mut app, "edit.copy");
    app.session.set_tool_option("textSelection", &json!({"id": id, "start": 9, "end": 9}));
    menu(&mut app, "edit.paste");
    assert_eq!(text(&app), "Old wordsOld", "before the copy reaches the clipboard");
    copy_elsewhere(&board, vec![]);
    menu(&mut app, "edit.paste");
    for events in held_paste(&Seen::Nothing) {
        frame(&mut app, events);
    }
    assert_eq!(text(&app), "Old wordsOld", "the clipboard was emptied");
    board.borrow_mut().unreadable = true;
    menu(&mut app, "edit.paste");
    assert_eq!((text(&app).as_str(), app.ui.status.as_str()), ("Old wordsOld", NOT_READ));
    board.borrow_mut().unreadable = false;
    copy_elsewhere(&board, vec![(TEXT, b" and new".to_vec())]);
    menu(&mut app, "edit.paste");
    assert_eq!(text(&app), "Old wordsOld and new", "another app's text");
}

/// A V typed is no paste, whatever is held as it goes up.
#[test]
fn a_typed_v_is_no_paste() {
    let (mut app, board) = app();
    copy_elsewhere(&board, vec![(PNG, blue_png())]);
    frame(&mut app, vec![]);
    frame(&mut app, vec![key(egui::Key::V, true, egui::Modifiers::NONE)]);
    frame(&mut app, vec![key(egui::Key::V, false, egui::Modifiers::COMMAND)]);
    frame(&mut app, vec![]);
    assert_eq!(count(&app), 0);
}

/// Cmd+V in a text field is the field's, whatever the clipboard holds: no object lands on the canvas
/// behind it, nor when the field loses the keyboard with the chord still held.
#[test]
fn a_paste_chord_in_a_field_pastes_nothing_on_the_canvas() {
    for (what, seen, flavours) in [
        ("a picture", Seen::Picture, vec![(PNG, blue_png())]),
        ("an image file", Seen::Nothing, vec![(PNG, blue_png())]),
        ("nothing", Seen::Nothing, vec![]),
    ] {
        for leave in [false, true] {
            let (mut app, board) = app();
            copy_rect(&mut app);
            copy_elsewhere(&board, flavours.clone());
            let (ctx, field) = (egui::Context::default(), egui::Id::unique("field"));
            let mut text = String::new();
            let mut frame = |app: &mut LocalvectorApp, events: Vec<egui::Event>, focused: bool| {
                let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                    app.logic(ui.ctx());
                    let response = ui.add(egui::TextEdit::singleline(&mut text).id(field));
                    if focused {
                        response.request_focus();
                    } else {
                        response.surrender_focus();
                    }
                });
                out.textures_delta.clear();
            };
            for _ in 0..3 {
                frame(&mut app, vec![], true);
            }
            assert!(ctx.egui_wants_keyboard_input(), "the field has the keyboard");
            let before = count(&app);
            for (at, events) in held_paste(&seen).into_iter().enumerate() {
                // The modifier, the press, and then the first repeat.
                frame(&mut app, events, !(leave && at >= 1));
            }
            assert_eq!(count(&app), before, "{what}, the field left: {leave}");
        }
    }
}

#[test]
fn without_the_service_plain_text_is_still_not_pasted() {
    // The web: SVG text through egui only (see shortcuts' copy_and_paste_events_use_the_system_clipboard).
    let mut app = LocalvectorApp::new(Session::new(), Default::default());
    run(&mut app, "file.new", json!({"width": 200, "height": 200}));
    frame(&mut app, vec![]);
    frame(&mut app, vec![key(egui::Key::V, true, egui::Modifiers::COMMAND)]);
    frame(&mut app, vec![key(egui::Key::V, false, egui::Modifiers::COMMAND)]);
    frame(&mut app, vec![egui::Event::Paste("hello".into())]);
    assert_eq!(count(&app), 0);
}

#[test]
fn a_picture_the_host_read_from_a_paste_pastes_without_the_service() {
    // The web: the page's paste event carries the picture, egui's Paste event no text.
    let mut app = LocalvectorApp::new(Session::new(), Default::default());
    run(&mut app, "file.new", json!({"width": 400, "height": 300}));
    let v = app.view_mut().unwrap();
    (v.center, v.fitted) = (Point::new(250.0, 180.0), true);
    let ctx = egui::Context::default();
    app.paste_from_host(&ctx, Flavour { mime: PNG, data: blue_png() }, egui::Modifiers::COMMAND);
    let n = &pasted(&app)[0];
    let NodeKind::Image(im) = &n.kind else { panic!("not an image: {:?}", n.kind) };
    assert!(im.link.is_none() && (im.width, im.height) == (4, 2));
    assert!((n.geometric_bounds().unwrap().center() - Point::new(250.0, 180.0)).hypot() < 1e-6);
    // Cmd+Shift+V held: Paste in Place, where the picture was put (the view's centre) again.
    app.paste_from_host(&ctx, Flavour { mime: PNG, data: blue_png() }, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT);
    assert_eq!(count(&app), 2);
    // A picture that isn't one pastes nothing, the stale internal clipboard neither.
    app.paste_from_host(&ctx, Flavour { mime: PNG, data: b"not a picture".to_vec() }, egui::Modifiers::COMMAND);
    assert_eq!(count(&app), 2);
    assert!(app.ui.status.starts_with("Couldn't paste"), "{}", app.ui.status);
    // A copied SVG file pastes as art.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>"#;
    app.paste_from_host(&ctx, Flavour { mime: SVG, data: svg.as_bytes().to_vec() }, egui::Modifiers::COMMAND);
    assert!(matches!(pasted(&app)[0].kind, NodeKind::Path { .. }));
}
