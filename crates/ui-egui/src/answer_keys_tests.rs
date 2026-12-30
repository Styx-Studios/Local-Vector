//! One press of a key, one question: the held Enter, the held Escape and the key a system dialog leaves
//! down, on the real window where the window is what matters.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Event, Modifiers};
use serde_json::json;

use super::*;
use crate::dialogs::{self, confirm};
use crate::test_window::Window;
use crate::{FilePick, LocalvectorApp, Services};

fn key(key: Key, pressed: bool) -> Event {
    Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE }
}

/// The kind of the dialog on the screen.
fn asks(app: &LocalvectorApp) -> Option<&str> {
    app.ui.dialog.as_ref().map(|d| d.kind.as_str())
}

/// The app's window, whose Save dialogs answer `picks` and whose files go to the list.
fn window(picks: &'static str) -> (Window, Rc<RefCell<Vec<String>>>) {
    let mut window = Window::new();
    let written = Rc::new(RefCell::new(vec![]));
    let list = written.clone();
    window.app.services.pick_save = Some(Box::new(move |_: &FilePick| Some(picks.to_string())));
    window.app.services.write = Some(Box::new(move |path: &str, _: &[u8]| {
        list.borrow_mut().push(path.to_string());
        Ok(())
    }));
    (window, written)
}

/// The system repeats a held key: each comes as a press.
fn hold(window: &mut Window, k: Key, times: usize) {
    for _ in 0..times {
        window.frame(vec![key(k, true)]);
    }
}

/// Lets `k` go, and presses it again as a person does.
fn press_again(window: &mut Window, k: Key) {
    window.frame(vec![key(k, false)]);
    window.frame(vec![key(k, true)]);
    window.frame(vec![key(k, false)]);
}

#[test]
fn a_held_enter_does_not_answer_save_changes() {
    let (mut window, written) = window("out.vectorcraft");
    // Down since before the question, for whatever put it up.
    window.app.select_tool("rectangle");
    window.frame(vec![key(Key::Enter, true)]);
    window.app.run("file.close", json!({})).unwrap();
    hold(&mut window, Key::Enter, 20);
    assert_eq!(asks(&window.app), Some(crate::unsaved::KIND), "nobody has read it");
    assert!(written.borrow().is_empty(), "saved over the file: {written:?}");
    press_again(&mut window, Key::Enter);
    assert_eq!(asks(&window.app), None, "a press of its own answers");
    assert_eq!(*written.borrow(), ["out.vectorcraft"]);
}

/// Enter pressed as the question comes up belongs to what put it up.
#[test]
fn the_enter_of_the_pass_that_shows_the_question_is_not_its_answer() {
    let (mut window, written) = window("out.vectorcraft");
    window.app.run("file.close", json!({})).unwrap();
    window.frame(vec![key(Key::Enter, true), key(Key::Enter, false)]);
    assert_eq!(asks(&window.app), Some(crate::unsaved::KIND));
    assert!(written.borrow().is_empty());
    window.frame(vec![key(Key::Enter, true), key(Key::Enter, false)]);
    assert_eq!(asks(&window.app), None);
}

/// Quit asks about each document: the Enter that saves the first is not the answer about the second.
#[test]
fn each_document_is_a_question_of_its_own() {
    let (mut window, written) = window("out.vectorcraft");
    window.app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    window.app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    window.app.run("app.quit", json!({})).unwrap();
    window.frame(vec![]);
    hold(&mut window, Key::Enter, 20);
    assert_eq!(written.borrow().len(), 1, "one press, one document");
    assert_eq!(asks(&window.app), Some(crate::unsaved::KIND));
    press_again(&mut window, Key::Enter);
    assert_eq!((written.borrow().len(), window.app.ui.status.as_str()), (2, "quit"));
}

/// The Enter that closed the system's Save dialog is still down when the window has the keyboard back,
/// and egui no longer knows it is: its repeats come as new presses.
#[test]
fn the_enter_that_closed_a_system_dialog_does_not_confirm_the_options() {
    let (mut window, written) = window("art.svg");
    window.frame(vec![Event::WindowFocused(false)]);
    window.app.run("file.saveAs", json!({})).unwrap();
    assert_eq!(asks(&window.app), Some("svgOptions"));
    window.frame(vec![Event::WindowFocused(true)]);
    // The first repeat takes up to a second.
    for _ in 0..30 {
        window.frame(vec![]);
    }
    hold(&mut window, Key::Enter, 20);
    assert_eq!(asks(&window.app), Some("svgOptions"));
    assert!(written.borrow().is_empty(), "{written:?}");
    press_again(&mut window, Key::Enter);
    assert_eq!(asks(&window.app), None);
    assert_eq!(*written.borrow(), ["art.svg"]);
}

/// What a system dialog left behind ends by itself: with the key up since before, nothing says so.
#[test]
fn a_press_long_after_a_system_dialog_answers() {
    let (mut window, _) = window("art.svg");
    window.app.run("file.saveAs", json!({})).unwrap();
    window.frame(vec![Event::WindowFocused(false)]);
    window.frame(vec![Event::WindowFocused(true)]);
    for _ in 0..90 {
        window.frame(vec![]);
    }
    window.frame(vec![key(Key::Enter, true)]);
    assert_eq!(asks(&window.app), None);
}

/// A system dialog that never took the keyboard gives none back: a press long after it answers too.
#[test]
fn a_press_long_after_a_dialog_that_took_no_keyboard_is_heard() {
    let ctx = Context::default();
    let mut heard = vec![];
    for (time, down) in [(0.0, false), (0.1, false), (0.5, true), (5.0, true)] {
        let events = if down { vec![key(Key::Enter, true)] } else { vec![] };
        let mut out = ctx.run_ui(egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
            begin_pass(ui.ctx(), time == 0.0, false);
            heard.push(went_down(ui.ctx(), Key::Enter));
        });
        out.textures_delta.clear();
        // Let go, as the system reports it.
        ctx.input_mut(|i| i.keys_down.clear());
    }
    assert_eq!(heard, [false, false, false, true]);
}

/// Escape held closes the dialog and stops there; pressed again it leaves the full screen.
#[test]
fn a_held_escape_answers_once() {
    let mut window = Window::new();
    window.app.run("view.screenMode", json!({"mode": 1})).unwrap();
    confirm::ask(&mut window.app, "Delete the swatch?", "", "edit.clear", json!({}));
    window.frame(vec![]);
    window.frame(vec![]);
    hold(&mut window, Key::Escape, 20);
    assert_eq!((asks(&window.app), window.app.ui.screen_mode), (None, 1), "only the dialog");
    press_again(&mut window, Key::Escape);
    assert_eq!(window.app.ui.screen_mode, 0);
}

/// A dialog and the window of a long export under it: Escape is the dialog's.
#[test]
fn escape_answers_the_dialog_and_not_the_window_under_it() {
    let mut app = LocalvectorApp::new(localvector_engine::Session::new(), Services::default());
    confirm::ask(&mut app, "Delete the swatch?", "", "edit.clear", json!({}));
    let ctx = Context::default();
    let mut stopped = false;
    let mut pass = |app: &mut LocalvectorApp, events: Vec<Event>| {
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            crate::shortcuts::handle(app, ui.ctx());
            dialogs::show(app, ui.ctx());
            stopped |= crate::export_progress::window(ui.ctx(), "test-progress", "Exporting", |_| {}).is_some();
        });
        out.textures_delta.clear();
        stopped
    };
    pass(&mut app, vec![]);
    pass(&mut app, vec![]);
    assert!(!pass(&mut app, vec![key(Key::Escape, true)]), "the export stopped too");
    assert!(app.ui.dialog.is_none());
    pass(&mut app, vec![key(Key::Escape, false)]);
    assert!(pass(&mut app, vec![key(Key::Escape, true)]), "now it is the export's");
}

/// A button with the focus, and the dialog it opens, drawn later in the same pass: what a menu item
/// is to the menu bar.
struct Opener {
    app: LocalvectorApp,
    ctx: Context,
    clicks: usize,
}

impl Opener {
    fn new() -> Self {
        let mut app = LocalvectorApp::new(localvector_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
        app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
        let mut opener = Self { app, ctx: Context::default(), clicks: 0 };
        opener.pass(vec![], true);
        opener.pass(vec![], false);
        opener
    }

    fn pass(&mut self, events: Vec<Event>, focus: bool) {
        let (app, clicks) = (&mut self.app, &mut self.clicks);
        let mut out = self.ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            begin_pass(ui.ctx(), false, false);
            let item = ui.button("Delete…");
            if focus {
                item.request_focus();
            }
            if item.clicked() {
                *clicks += 1;
                confirm::ask(app, "Delete the art?", "", "edit.clear", json!({}));
            }
            dialogs::show(app, ui.ctx());
        });
        out.textures_delta.clear();
    }

    fn objects(&self) -> usize {
        self.app.session.doc().unwrap().doc.layers[0].children().map_or(0, |c| c.len())
    }
}

#[test]
fn enter_or_space_on_a_menu_item_opens_its_dialog_and_does_not_confirm_it() {
    for k in [Key::Enter, Key::Space] {
        let mut opener = Opener::new();
        for _ in 0..20 {
            opener.pass(vec![key(k, true)], false);
        }
        assert_eq!((opener.clicks, asks(&opener.app), opener.objects()), (1, Some(confirm::KIND), 1), "{k:?}");
        opener.pass(vec![key(k, false)], false);
        // The item behind doesn't keep the keyboard: this Enter is the dialog's.
        opener.pass(vec![key(Key::Enter, false)], false);
        opener.pass(vec![key(Key::Enter, true)], false);
        assert_eq!((opener.clicks, asks(&opener.app), opener.objects()), (1, None, 0), "{k:?}");
    }
}

/// With the focus on a button, Enter is that button's click and not the default answer too.
#[test]
fn enter_on_a_focused_button_is_only_its_click() {
    let ctx = Context::default();
    let pass = |events: Vec<Event>, focus: bool| {
        let mut said = (false, false);
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            begin_pass(ui.ctx(), false, false);
            let turn = asking(ui.ctx(), Id::unique("place"), Id::unique("question"));
            let cancel = ui.button("Cancel");
            if focus {
                cancel.request_focus();
            }
            said = (cancel.clicked(), enter(ui.ctx(), turn));
        });
        out.textures_delta.clear();
        said
    };
    pass(vec![], false);
    pass(vec![], true);
    assert_eq!(pass(vec![key(Key::Enter, true)], false), (true, false));
}

/// In a field of several lines Enter is a new line, held too, and never the OK.
#[test]
fn enter_in_a_field_of_several_lines_is_a_new_line() {
    let ctx = Context::default();
    let mut text = String::new();
    let mut confirmed = false;
    let mut pass = |events: Vec<Event>, focus: bool| {
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            begin_pass(ui.ctx(), false, false);
            let turn = asking(ui.ctx(), Id::unique("place"), Id::unique("question"));
            let field = ui.text_edit_multiline(&mut text);
            if focus {
                field.request_focus();
            }
            lines(&field);
            confirmed |= enter(ui.ctx(), turn);
        });
        out.textures_delta.clear();
    };
    pass(vec![], true);
    pass(vec![], false);
    for _ in 0..3 {
        pass(vec![key(Key::Enter, true)], false);
    }
    assert_eq!((text.as_str(), confirmed), ("\n\n\n", false));
}

/// A question that comes up while a floating panel's own window has the keyboard: the key held there
/// goes on in this window as a new press.
#[test]
fn a_key_held_in_another_window_does_not_answer_the_question_it_opens() {
    let ctx = Context::default();
    let pass = |events: Vec<Event>, focused: bool, asks: bool| {
        let mut answered = false;
        let mut out = ctx.run_ui(egui::RawInput { events, focused, ..Default::default() }, |ui| {
            begin_pass(ui.ctx(), false, false);
            if asks {
                let turn = asking(ui.ctx(), Id::unique("place"), Id::unique("question"));
                answered = enter(ui.ctx(), turn);
            }
        });
        out.textures_delta.clear();
        answered
    };
    pass(vec![], false, false);
    pass(vec![], false, true);
    assert!(!pass(vec![Event::WindowFocused(true), key(Key::Enter, true)], true, true));
    for _ in 0..10 {
        assert!(!pass(vec![key(Key::Enter, true)], true, true));
    }
    pass(vec![key(Key::Enter, false)], true, true);
    assert!(pass(vec![key(Key::Enter, true)], true, true));
}

/// Only Enter accepts what nobody has read: an Escape or a Space right after the window has the keyboard back
/// was pressed by the person, who would have to press it again.
#[test]
fn escape_and_space_answer_at_once_in_a_window_that_comes_back() {
    let ctx = Context::default();
    let pass = |events: Vec<Event>, focused: bool| {
        let mut heard = (false, 0);
        let mut out = ctx.run_ui(egui::RawInput { events, focused, ..Default::default() }, |ui| {
            begin_pass(ui.ctx(), false, false);
            let turn = asking(ui.ctx(), Id::unique("place"), Id::unique("question"));
            let typed = ui.input(|i| i.events.iter().filter(|e| matches!(e, Event::Text(_))).count());
            heard = (escape(ui.ctx(), turn), typed);
        });
        out.textures_delta.clear();
        heard
    };
    pass(vec![], false);
    pass(vec![], false);
    assert_eq!(pass(vec![Event::WindowFocused(true), key(Key::Space, true), Event::Text(" ".into())], true), (false, 1), "Space");
    assert_eq!(pass(vec![key(Key::Space, false), key(Key::Escape, true)], true), (true, 0), "Escape");
}

/// After a system dialog: a Space in a field or in the art's text is written, and an Escape still down from
/// closing that dialog doesn't cancel the one under it.
#[test]
fn a_space_after_a_system_dialog_is_written_and_a_held_escape_is_not_an_answer() {
    for type_tool in [false, true] {
        let ctx = Context::default();
        let mut text = String::new();
        let mut events_left = 0;
        let mut pass = |events: Vec<Event>, closed: bool| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                begin_pass(ui.ctx(), closed, type_tool);
                events_left = ui.input(|i| i.events.len());
                if !type_tool {
                    ui.text_edit_singleline(&mut text).request_focus();
                }
            });
            out.textures_delta.clear();
        };
        pass(vec![], false);
        pass(vec![], false);
        pass(vec![], true);
        pass(vec![Event::WindowFocused(true), key(Key::Space, true), Event::Text(" ".into())], false);
        assert_eq!(events_left, 3, "the art's text: {type_tool}");
        assert_eq!(text, if type_tool { "" } else { " " });
    }

    let (mut window, _) = window("art.svg");
    window.frame(vec![Event::WindowFocused(false)]);
    window.app.run("file.saveAs", json!({})).unwrap();
    window.frame(vec![Event::WindowFocused(true)]);
    hold(&mut window, Key::Escape, 20);
    assert_eq!(asks(&window.app), Some("svgOptions"));
    press_again(&mut window, Key::Escape);
    assert_eq!(asks(&window.app), None);
}

/// A held Space writes spaces where text is written, and clicks a button once.
#[test]
fn the_repeats_of_space_go_with_what_they_type() {
    let ctx = Context::default();
    let pass = |type_tool: bool| {
        let mut left = 0;
        let events = vec![key(Key::Space, true), Event::Text(" ".into())];
        let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            begin_pass(ui.ctx(), false, type_tool);
            left = ui.input(|i| i.events.len());
        });
        out.textures_delta.clear();
        left
    };
    assert_eq!(pass(false), 2, "the press");
    assert_eq!(pass(false), 0, "its repeat");
    assert_eq!(pass(true), 2, "in the art's text it goes on");
}

/// The pass that puts a question up: its keys reach nothing drawn from there on, whether or not that asks whose
/// turn it is, and a question that nothing drew hears none.
#[test]
fn the_keys_of_the_first_pass_reach_nothing_drawn_after_the_question() {
    let ctx = Context::default();
    let events = KEYS.map(|k| key(k, true)).to_vec();
    let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
        assert!(!enter(ui.ctx(), Turn::New), "not even while the key is in the input");
        assert_eq!(turn(ui.ctx(), Id::unique("place")), Turn::New, "not asked");
        asking(ui.ctx(), Id::unique("place"), Id::unique("question"));
        assert!(ui.input(|i| i.events.is_empty()));
    });
    out.textures_delta.clear();
}

/// A held key is taken, and does nothing.
#[test]
fn a_held_key_is_taken_without_a_press() {
    let ctx = Context::default();
    let mut took = vec![];
    for _ in 0..2 {
        let mut out = ctx.run_ui(egui::RawInput { events: vec![key(Key::Delete, true)], ..Default::default() }, |ui| {
            took.push((take_press(ui.ctx(), Key::Delete), ui.input(|i| i.events.len())));
        });
        out.textures_delta.clear();
    }
    assert_eq!(took, [(true, 0), (false, 0)]);
}

/// The key a system dialog left down, when the keyboard comes back late, and when it goes away again: the system
/// reports then that every key went up.
#[test]
fn a_key_left_down_is_known_however_the_keyboard_comes_back() {
    let late: Vec<(f64, Vec<Event>)> = vec![(0.1, vec![]), (5.0, vec![Event::WindowFocused(true), key(Key::Enter, true)])];
    let away_again = vec![
        (0.1, vec![Event::WindowFocused(true), key(Key::Enter, false), Event::WindowFocused(false)]),
        (0.3, vec![Event::WindowFocused(true), key(Key::Enter, true)]),
    ];
    for passes in [late, away_again] {
        let ctx = Context::default();
        let mut heard = false;
        for (time, events) in std::iter::once((0.0, vec![])).chain(passes) {
            let input = egui::RawInput { time: Some(time), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                begin_pass(ui.ctx(), time == 0.0, false);
                heard |= went_down(ui.ctx(), Key::Enter);
            });
            out.textures_delta.clear();
        }
        assert!(!heard);
    }
}

/// A second press that comes as the question about the next document does was made before anybody read it.
#[test]
fn a_press_as_the_next_document_is_asked_about_does_not_answer() {
    let (mut window, written) = window("out.vectorcraft");
    // Files already: no system dialog comes between the two questions.
    window.app.session.doc_mut().unwrap().path = Some("/docs/a.vectorcraft".into());
    window.app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    window.app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    window.app.session.doc_mut().unwrap().path = Some("/docs/b.vectorcraft".into());
    window.app.run("app.quit", json!({})).unwrap();
    window.frame(vec![]);
    window.frame(vec![]);
    for saved in [1, 1, 2] {
        window.frame(vec![key(Key::Enter, true), key(Key::Enter, false)]);
        assert_eq!(written.borrow().len(), saved);
    }
}
