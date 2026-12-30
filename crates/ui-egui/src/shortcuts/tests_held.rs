//! A held shortcut runs its command once, except the small steps a person holds the key for.

use egui::{Event, Key, Modifiers};
use serde_json::json;

use crate::test_window::Window;

const CMD: Modifiers = Modifiers::COMMAND;

/// Holds `key` for `times` frames: the system sends a press for each.
fn hold(window: &mut Window, key: Key, modifiers: Modifiers, times: usize) {
    let event = |pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
    let mut events = vec![Event::ModifiersChanged(modifiers)];
    for _ in 0..times {
        events.push(event(true));
        if key.name().len() == 1 && modifiers.is_none() {
            events.push(Event::Text(key.name().to_lowercase()));
        }
        window.frame(std::mem::take(&mut events));
    }
    window.frame(vec![event(false), Event::ModifiersChanged(Modifiers::NONE)]);
    window.frame(vec![]);
}

fn documents(window: &Window) -> usize {
    window.app.session.documents().len()
}

#[test]
fn a_held_close_shuts_one_document() {
    let mut window = Window::new();
    for _ in 0..4 {
        window.app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    }
    window.frame(vec![]);
    let open = documents(&window);
    hold(&mut window, Key::W, CMD, 10);
    assert_eq!(documents(&window), open - 1);
    hold(&mut window, Key::W, CMD, 10);
    assert_eq!(documents(&window), open - 2, "pressed again it closes the next");
}

#[test]
fn a_held_delete_takes_one_artboard_and_one_layer() {
    let mut window = Window::new();
    window.app.run("file.new", json!({"width": 100, "height": 100, "artboards": 4})).unwrap();
    window.app.select_tool("artboard");
    window.frame(vec![]);
    let boards = |window: &Window| window.app.session.doc().unwrap().doc.artboards.len();
    hold(&mut window, Key::Delete, Modifiers::NONE, 10);
    assert_eq!(boards(&window), 3);

    window.app.select_tool("selection");
    for _ in 0..3 {
        window.app.run("layer.new", json!({})).unwrap();
    }
    window.app.run("window.panel", json!({"panel": "layers"})).unwrap();
    window.frame(vec![]);
    let layers = |window: &Window| window.app.session.doc().unwrap().doc.layers.len();
    let before = layers(&window);
    // As after a click on a row.
    crate::panels::set_row_keys(&window.ctx, crate::panels::layers::ROW_KEYS, true);
    hold(&mut window, Key::Delete, Modifiers::NONE, 10);
    assert_eq!(layers(&window), before - 1);
}

/// One letter chooses a tool or runs a command once: held, F would go round the screen modes.
#[test]
fn a_held_letter_runs_its_command_once() {
    let mut window = Window::new();
    hold(&mut window, Key::F, Modifiers::NONE, 2);
    assert_eq!(window.app.ui.screen_mode, 1);
}

#[test]
fn undo_redo_zoom_and_the_arrows_go_on_while_held() {
    let mut window = Window::new();
    for _ in 0..5 {
        window.app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 5, "height": 5})).unwrap();
    }
    window.frame(vec![]);
    let undo = |window: &Window| window.app.session.active().unwrap().history.undo.len();
    let steps = undo(&window);
    hold(&mut window, Key::Z, CMD, 4);
    assert_eq!(undo(&window), steps - 4, "Undo");
    hold(&mut window, Key::Z, CMD | Modifiers::SHIFT, 3);
    assert_eq!(undo(&window), steps - 1, "Redo");

    let zoom = window.app.views[0].zoom;
    hold(&mut window, Key::Equals, CMD, 1);
    let once = window.app.views[0].zoom;
    assert!(once > zoom);
    hold(&mut window, Key::Equals, CMD, 3);
    let held = window.app.views[0].zoom;
    hold(&mut window, Key::Minus, CMD, 2);
    assert!(held > once && window.app.views[0].zoom < held, "Zoom In {zoom} {once} {held}");

    window.app.run("select.all", json!({})).unwrap();
    let left = |window: &Window| {
        let doc = &window.app.session.doc().unwrap().doc;
        doc.layers[0].children().unwrap()[0].geometric_bounds().unwrap().x0
    };
    let at = left(&window);
    hold(&mut window, Key::ArrowRight, Modifiers::NONE, 1);
    let step = left(&window) - at;
    assert!(step > 0.0);
    hold(&mut window, Key::ArrowRight, Modifiers::NONE, 5);
    assert!((left(&window) - at - 6.0 * step).abs() < 1e-6, "the arrows");
}
