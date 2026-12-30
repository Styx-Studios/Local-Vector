//! Ctrl+W and Ctrl+Tab with a layer's name still in its field.

use egui::{Event, Id, Key, Modifiers};
use serde_json::json;

use crate::test_window::Window;

/// As the system reports Ctrl on Windows and Linux: a field deletes a word on this Ctrl+W.
const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };

/// The name of the first layer of document `at`.
fn layer(window: &Window, at: usize) -> String {
    window.app.session.documents()[at].doc.layers[0].name.clone().unwrap_or_default()
}

/// Two documents, the first active, with "Sky" typed in the name of its layer and not taken yet.
fn typing_a_name() -> Window {
    let mut window = Window::new();
    window.app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    window.app.run("document.activate", json!({"index": 0})).unwrap();
    window.app.run("window.panel", json!({"panel": "layers"})).unwrap();
    window.frame(vec![]);
    let id = window.app.session.active().unwrap().doc.layers[0].id.0;
    window.ctx.data_mut(|d| d.insert_temp(Id::unique("layers-rename"), (id, String::new())));
    for _ in 0..3 {
        window.frame(vec![]);
    }
    window.frame(vec![Event::Text("Sky".into())]);
    assert!(window.ctx.text_edit_focused() && !layer(&window, 0).contains("Sky"), "the name is being typed");
    window
}

#[test]
fn ctrl_w_in_a_field_takes_the_name_and_closes() {
    let mut window = typing_a_name();
    window.press(Key::W, CTRL);
    window.frame(vec![]);
    assert_eq!(window.app.ui.dialog.as_ref().map(|d| d.kind.as_str()), Some(crate::unsaved::KIND));
    assert!(layer(&window, 0).contains("Sky"), "{}", layer(&window, 0));
}

#[test]
fn ctrl_tab_in_a_field_leaves_the_name_in_its_document() {
    for modifiers in [CTRL, CTRL | Modifiers::SHIFT] {
        let mut window = typing_a_name();
        let other = layer(&window, 1);
        window.press(Key::Tab, modifiers);
        window.frame(vec![]);
        assert_eq!(window.app.session.active_index(), Some(1));
        assert!(layer(&window, 0).contains("Sky"), "{}", layer(&window, 0));
        assert_eq!(layer(&window, 1), other);
    }
}

/// The other keys are the field's, those with Ctrl too.
#[test]
fn the_other_keys_stay_in_the_field() {
    let mut window = typing_a_name();
    window.press(Key::P, Modifiers::NONE);
    window.press(Key::A, CTRL);
    assert!(window.ctx.text_edit_focused());
    assert_eq!((window.app.session.tool_id(), window.app.session.active_index()), ("selection", Some(0)));
}

/// The presses that close, alone in a window → whether a close is on its way.
fn asks_to_close(presses: &[Vec<Event>]) -> bool {
    let mut app = Window::new().app;
    let ctx = egui::Context::default();
    for (at, events) in presses.iter().enumerate() {
        let last = at + 1 == presses.len();
        let mut out = ctx.run_ui(egui::RawInput { events: events.clone(), ..Default::default() }, |ui| {
            if last {
                super::handle(&mut app, ui.ctx());
            }
        });
        out.textures_delta.clear();
    }
    app.close_is_under_way()
}

/// Ctrl+W held since before the field had the keyboard closes nothing more, and a letter typed with AltGr, which
/// Windows reports with Ctrl and Alt, is the field's.
#[test]
fn a_held_ctrl_w_and_a_letter_of_alt_gr_close_nothing() {
    let press = |modifiers| Event::Key { key: Key::W, physical_key: Some(Key::W), pressed: true, repeat: false, modifiers };
    assert!(asks_to_close(&[vec![press(CTRL)]]));
    assert!(!asks_to_close(&[vec![press(CTRL)], vec![press(CTRL)]]), "held");
    let alt_gr = CTRL | Modifiers::ALT;
    assert!(asks_to_close(&[vec![press(alt_gr)]]), "Ctrl+Alt+W closes all");
    assert!(!asks_to_close(&[vec![press(alt_gr), Event::Text("ł".into())]]), "AltGr+W");
}

/// The text of the field brought up a question: it is about this document, which stays.
#[test]
fn ctrl_tab_stays_when_the_field_asks_something() {
    let mut window = typing_a_name();
    let tab = Event::Key { key: Key::Tab, physical_key: Some(Key::Tab), pressed: true, repeat: false, modifiers: CTRL };
    window.frame(vec![Event::ModifiersChanged(CTRL), tab]);
    window.app.ui.dialog = Some(crate::state::Dialog::new("newDocument", json!({})));
    window.frame(vec![]);
    window.frame(vec![]);
    assert_eq!(window.app.session.active_index(), Some(0));
}
