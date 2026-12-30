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
