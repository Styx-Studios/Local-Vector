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

/// An id without a shortcut in the list would say that something repeats which no key runs.
#[test]
fn every_command_that_repeats_has_a_shortcut() {
    for id in super::REPEATS {
        assert!(crate::shortcut_editor::default_of(id).and_then(super::parse).is_some(), "{id} has no shortcut to hold");
    }
}

#[test]
fn the_order_and_the_selection_go_on_step_by_step_while_held() {
    let mut window = Window::new();
    let ids: Vec<u64> = (0..5)
        .map(|n| {
            let made = window.app.run("shape.rectangle", json!({"x": 10 * n, "y": 40, "width": 5, "height": 5})).unwrap();
            made["id"].as_u64().unwrap()
        })
        .collect();
    let place = |window: &Window, id: u64| {
        let doc = &window.app.session.doc().unwrap().doc;
        doc.layers[0].children().unwrap().iter().position(|n| n.id.0 == id).unwrap()
    };
    let selected = |window: &Window| window.app.session.doc().unwrap().selection.objects.iter().map(|id| id.0).collect::<Vec<_>>();
    let alt = CMD | Modifiers::ALT;
    window.app.run("select.set", json!({"ids": [ids[0]]})).unwrap();
    window.frame(vec![]);
    let first = place(&window, ids[0]);
    hold(&mut window, Key::CloseBracket, CMD, 3);
    assert_eq!(place(&window, ids[0]), first + 3, "Bring Forward");
    hold(&mut window, Key::OpenBracket, CMD, 3);
    assert_eq!(place(&window, ids[0]), first, "Send Backward");
    hold(&mut window, Key::CloseBracket, alt, 3);
    assert_eq!(selected(&window), [ids[3]], "Next Object Above");
    hold(&mut window, Key::OpenBracket, alt, 2);
    assert_eq!(selected(&window), [ids[1]], "Next Object Below");
}

#[test]
fn the_size_of_type_goes_on_while_held() {
    let mut window = Window::new();
    let made = window.app.run("text.create", json!({"x": 20, "y": 60, "text": "Ab", "size": 40})).unwrap();
    window.app.run("select.set", json!({"ids": [made["id"]]})).unwrap();
    window.frame(vec![]);
    let size = |window: &Window| {
        let st = window.app.session.doc().unwrap();
        let node = st.doc.node(st.selection.objects[0]).unwrap();
        let localvector_doc::NodeKind::Text(text) = &node.kind else { panic!("not text") };
        text.runs[0].style.size
    };
    let shift = CMD | Modifiers::SHIFT;
    // Shift+. and Shift+, reach the app as the key of their position.
    hold(&mut window, Key::Period, shift, 3);
    assert_eq!(size(&window), 46.0, "2 pt each time");
    hold(&mut window, Key::Comma, shift, 3);
    assert_eq!(size(&window), 40.0);
    hold(&mut window, Key::Period, shift | Modifiers::ALT, 2);
    assert_eq!(size(&window), 60.0, "10 pt each time");
    hold(&mut window, Key::Comma, shift | Modifiers::ALT, 2);
    assert_eq!(size(&window), 40.0);
}

/// Each run of it makes the change of the last one again: held, the art would run off the page.
#[test]
fn a_held_transform_again_runs_once() {
    let mut window = Window::new();
    window.app.run("select.all", json!({})).unwrap();
    window.app.run("object.move", json!({"dx": 10, "dy": 0})).unwrap();
    window.frame(vec![]);
    let undo = |window: &Window| window.app.session.active().unwrap().history.undo.len();
    let before = undo(&window);
    hold(&mut window, Key::D, CMD, 5);
    assert_eq!(undo(&window), before + 1);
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

/// The letters by themselves, whatever the keymap made of the press before them.
#[test]
fn a_repeated_letter_chooses_nothing() {
    let mut window = Window::new();
    let ctx = egui::Context::default();
    for what in ["pressed", "held"] {
        let events = vec![
            Event::Key { key: Key::F, physical_key: Some(Key::F), pressed: true, repeat: false, modifiers: Modifiers::NONE },
            Event::Text("f".into()),
        ];
        ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| super::single_key_shortcuts(&mut window.app, ui.ctx()))
            .textures_delta
            .clear();
        assert_eq!(window.app.ui.screen_mode, 1, "{what}");
    }
}
