//! Ctrl+Z in a text field that shows one item after another: it takes back what was typed for the
//! item shown, and never brings in the text of the item before. (Graph Data's entry box, which
//! keeps the focus from cell to cell, has its own test beside the dialog.)

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use localvector_engine::Session;
use serde_json::{Value, json};

use crate::{LocalvectorApp, panels};

type Show = fn(&mut LocalvectorApp, &mut egui::Ui);
type Panel = Harness<'static, LocalvectorApp>;

/// `show` alone in a window, for a document with two rectangles, the first selected: the ids.
fn panel(show: Show) -> (Panel, [u64; 2]) {
    let mut app = LocalvectorApp::new(Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    let ids = [0, 60].map(|x| app.run("shape.rectangle", json!({"x": x, "y": 0, "width": 50, "height": 50})).unwrap()["id"].as_u64().unwrap());
    app.run("select.set", json!({"ids": [ids[0]]})).unwrap();
    let mut fonts = false;
    let mut panel = Harness::builder().with_size(egui::vec2(360.0, 500.0)).build_ui_state(
        move |ui, app: &mut LocalvectorApp| {
            if !std::mem::replace(&mut fonts, true) {
                crate::theme::install_fonts(ui.ctx());
                return;
            }
            show(app, ui);
        },
        app,
    );
    panel.run_steps(3);
    (panel, ids)
}

fn run(panel: &mut Panel, id: &str, params: Value) {
    panel.state_mut().run(id, params).unwrap();
    panel.run_steps(2);
}

/// The text of the field that shows `text`: clicks it, so it has the focus.
fn enter(panel: &mut Panel, role: Role, text: &str) {
    let field = panel.query_all_by_role(role).find(|n| n.value().as_deref() == Some(text)).unwrap_or_else(|| panic!("no field shows {text:?}"));
    field.click();
    panel.run_steps(3);
}

fn focused(panel: &Panel) -> String {
    let root = panel.root();
    let mut all = root.children_recursive();
    all.find(|n| n.is_focused()).and_then(|n| n.value()).expect("a focused field")
}

fn undo(panel: &mut Panel) -> String {
    panel.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    panel.run_steps(2);
    focused(panel)
}

/// Types in the field that shows `first`, goes on to another item with `next`, whose text in that
/// field is `second`, and undoes there.
fn undo_stays_in_its_item(mut panel: Panel, role: Role, [first, second]: [&str; 2], next: impl FnOnce(&mut Panel)) {
    enter(&mut panel, role, first);
    panel.event(egui::Event::Text("typed".into()));
    panel.run_steps(2);
    let typed = focused(&panel);
    assert!(typed.contains("typed"), "{typed}");
    // A click outside commits it.
    for pressed in [true, false] {
        let pos = egui::pos2(350.0, 495.0);
        panel.event(egui::Event::PointerMoved(pos));
        panel.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        panel.run_steps(2);
    }
    next(&mut panel);
    enter(&mut panel, role, second);
    assert_eq!(undo(&mut panel), second, "the text of the item before came in");
    // What is typed here is what undo takes back.
    panel.event(egui::Event::Text("more".into()));
    panel.run_steps(2);
    assert!(focused(&panel).contains("more"));
    assert_eq!(undo(&mut panel), second);
}

#[test]
fn undo_in_the_url_field_stays_in_its_object() {
    let (mut panel, ids) = panel(panels::attributes::show);
    run(&mut panel, "attributes.set", json!({"ids": [ids[0]], "url": "https://a.example"}));
    run(&mut panel, "select.set", json!({"ids": [ids[1]]}));
    run(&mut panel, "attributes.set", json!({"url": "https://b.example"}));
    run(&mut panel, "select.set", json!({"ids": [ids[0]]}));
    undo_stays_in_its_item(panel, Role::TextInput, ["https://a.example", "https://b.example"], |panel| {
        run(panel, "select.set", json!({"ids": [ids[1]]}));
    });
}

#[test]
fn undo_in_the_note_stays_in_its_object() {
    let (mut panel, ids) = panel(panels::attributes::show);
    run(&mut panel, "attributes.set", json!({"note": "first note"}));
    run(&mut panel, "select.set", json!({"ids": [ids[1]]}));
    run(&mut panel, "attributes.set", json!({"note": "second note"}));
    run(&mut panel, "select.set", json!({"ids": [ids[0]]}));
    undo_stays_in_its_item(panel, Role::MultilineTextInput, ["first note", "second note"], |panel| {
        run(panel, "select.set", json!({"ids": [ids[1]]}));
    });
}

#[test]
fn undo_in_the_script_field_stays_in_its_object() {
    let (mut panel, ids) = panel(panels::svg_interactivity::show);
    let event = localvector_doc::SVG_EVENTS[0];
    run(&mut panel, "svgInteractivity.setEvent", json!({"event": event, "script": "first()"}));
    run(&mut panel, "select.set", json!({"ids": [ids[1]]}));
    run(&mut panel, "svgInteractivity.setEvent", json!({"event": event, "script": "second()"}));
    run(&mut panel, "select.set", json!({"ids": [ids[0]]}));
    undo_stays_in_its_item(panel, Role::TextInput, ["first()", "second()"], |panel| {
        run(panel, "select.set", json!({"ids": [ids[1]]}));
    });
}

/// The rename fields of all rows are one field.
#[test]
fn undo_in_a_layers_name_stays_in_its_layer() {
    let (mut panel, _) = panel(panels::layers::show);
    run(&mut panel, "layer.new", json!({"name": "Clouds"}));
    let layers: Vec<(u64, String)> =
        panel.state().session.active().unwrap().doc.layers.iter().map(|l| (l.id.0, l.name.clone().unwrap_or_default())).collect();
    let rename = |panel: &mut Panel, (id, name): &(u64, String)| {
        let renaming = (*id, name.clone());
        panel.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("layers-rename"), renaming));
        panel.run_steps(3);
    };
    rename(&mut panel, &layers[0]);
    panel.event(egui::Event::Text("typed".into()));
    panel.run_steps(2);
    assert!(focused(&panel).contains("typed"));
    panel.key_press(Key::Enter);
    panel.run_steps(2);
    rename(&mut panel, &layers[1]);
    assert_eq!(undo(&mut panel), layers[1].1, "the name of the layer before came in");
}

/// A URL picked from the list beside the field is one step of the field's undo.
#[test]
fn undo_takes_back_a_recent_url() {
    let (mut panel, _) = panel(panels::attributes::show);
    for url in ["https://a.example", "https://b.example"] {
        run(&mut panel, "attributes.set", json!({"url": url}));
    }
    panel.get_by_label("Recent URLs").click();
    panel.run_steps(3);
    panel.get_all_by_label_contains("https://a.example").next().expect("the menu lists it").click();
    panel.run_steps(3);
    enter(&mut panel, Role::TextInput, "https://a.example");
    assert_eq!(undo(&mut panel), "https://b.example");
}
