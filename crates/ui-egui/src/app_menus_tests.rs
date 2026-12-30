//! What is drawn over the canvas and takes no focus keeps the keys from it, only while it is on the
//! screen, and nothing the app draws like that is missing from [`MENUS`].

use std::path::Path;

use egui::{Event, Modifiers};

use super::*;
use crate::test_window::Window;

type Open = (&'static str, fn(&mut Window));

/// Each menu, opened as its button does.
const OPEN: &[Open] = &[
    ("the tools behind a button", |window| {
        window.app.ui.flyout = Some(0);
        window.ctx.data_mut(|d| d.insert_temp(Id::unique("flyout-tools"), vec!["selection".to_string(), "directSelection".to_string()]));
    }),
    ("the All Tools drawer", |window| window.app.ui.tools_drawer = true),
    ("a menu of egui's", |window| {
        // As a click on a title of the menu bar does, which draws its popup: the first small button there that
        // opens one.
        let mut titles: Vec<egui::Rect> = window.ctx.viewport(|vp| {
            let widgets = vp.prev_pass.widgets.layers().flat_map(|(_, w)| w.iter());
            widgets.filter(|w| w.sense.senses_click() && !w.sense.senses_drag()).map(|w| w.rect).collect()
        });
        titles.retain(|r| r.is_positive() && r.bottom() < 40.0 && r.width() < 90.0);
        titles.sort_by(|a, b| a.left().total_cmp(&b.left()));
        for at in titles.iter().map(egui::Rect::center) {
            let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            window.frame(vec![Event::PointerMoved(at), button(true)]);
            window.frame(vec![button(false)]);
            if egui::Popup::is_any_open(&window.ctx) {
                break;
            }
        }
    }),
];

fn opened(open: fn(&mut Window)) -> Window {
    let mut window = Window::new();
    open(&mut window);
    window.frame(vec![]);
    window.frame(vec![]);
    window
}

#[test]
fn the_art_behind_an_open_menu_hears_no_key() {
    for (what, open) in OPEN {
        for key in [Key::Delete, Key::Backspace, Key::P, Key::ArrowRight, Key::Tab] {
            let mut window = opened(*open);
            assert!(keeps_the_keys(&window.app, &window.ctx), "{what}: open");
            let before = window.state();
            window.press(key, Modifiers::NONE);
            assert_eq!(window.state(), before, "{what}: {key:?}");
        }
    }
    // Without a menu each of them does something, or the test would prove nothing.
    for key in [Key::Delete, Key::Backspace, Key::P, Key::ArrowRight, Key::Tab] {
        let mut window = Window::new();
        let before = window.state();
        window.press(key, Modifiers::NONE);
        assert_ne!(window.state(), before, "{key:?}");
    }
}

/// Escape closes the menu and goes no further: the full screen stays.
#[test]
fn escape_closes_the_menu_alone() {
    for (what, open) in OPEN {
        let mut window = Window::new();
        window.app.run("view.screenMode", serde_json::json!({"mode": 1})).unwrap();
        open(&mut window);
        window.frame(vec![]);
        window.frame(vec![]);
        assert!(keeps_the_keys(&window.app, &window.ctx), "{what}: open");
        window.press(Key::Escape, Modifiers::NONE);
        assert!(!keeps_the_keys(&window.app, &window.ctx), "{what}: still open");
        assert_eq!(window.app.ui.screen_mode, 1, "{what}: it left the full screen too");
        window.press(Key::Escape, Modifiers::NONE);
        assert_eq!(window.app.ui.screen_mode, 0, "{what}");
    }
}

/// A drag on the canvas closes the app's own menus as the button goes down, and the keys are the art's again.
#[test]
fn a_drag_on_the_canvas_closes_the_menu() {
    let own: &[Open] = &OPEN[..2];
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    for (what, open) in own {
        let mut window = opened(*open);
        let at = window.app.canvas_rect.unwrap().center();
        window.frame(vec![Event::PointerMoved(at), button(at, true)]);
        assert!(window.app.ui.flyout.is_none() && !window.app.ui.tools_drawer, "{what}");
        let to = at + egui::vec2(60.0, 40.0);
        window.frame(vec![Event::PointerMoved(to)]);
        window.frame(vec![button(to, false)]);
        window.frame(vec![]);
        window.press(Key::P, Modifiers::NONE);
        assert_eq!(window.app.session.tool_id(), "pen", "{what}");
    }
}

/// A flag that stayed on with nothing on the screen (the toolbar hidden, the panel closed) doesn't take
/// the keyboard: nobody could tell why the app went deaf.
#[test]
fn a_menu_that_is_not_drawn_keeps_no_key() {
    let mut window = Window::new();
    window.app.ui.tools_drawer = true;
    window.frame(vec![]);
    window.frame(vec![]);
    assert!(keeps_the_keys(&window.app, &window.ctx));
    window.app.ui.screen_mode = 3;
    window.app.ui.transient_panel = Some("color".into());
    for _ in 0..3 {
        window.frame(vec![]);
    }
    assert!(window.app.ui.tools_drawer, "the flag is still on");
    assert!(!keeps_the_keys(&window.app, &window.ctx));
}

/// A held Delete behind About, which is no [`crate::state::Dialog`], and Escape puts it away.
#[test]
fn the_art_behind_about_hears_no_key() {
    let mut window = Window::new();
    window.app.ui.about = true;
    window.frame(vec![]);
    let before = window.state();
    for key in [Key::Delete, Key::P, Key::ArrowRight] {
        window.press(key, Modifiers::NONE);
    }
    assert_eq!(window.state(), before);
    window.press(Key::Escape, Modifiers::NONE);
    assert!(!window.app.ui.about);
    window.press(Key::Delete, Modifiers::NONE);
    assert_ne!(window.state(), before);
}

/// Each file that draws an `Area` which is no menu, how many it draws, and what they are.
const NOT_MENUS: &[(&str, usize, &str)] = &[
    ("canvas/task_bar.rs", 1, "the Contextual Task Bar, always there with a selection"),
    ("closing/notice.rs", 1, "a sentence that goes by itself and takes no click"),
    ("custom_toolbars.rs", 1, "a toolbar"),
    ("dialogs/gradient_stop.rs", 1, "a dialog"),
    ("dialogs/modal.rs", 1, "the backdrop of a dialog"),
    ("dialogs/revolve_gizmo.rs", 1, "part of a dialog"),
    ("dialogs/simplify_slider.rs", 2, "a dialog and its backdrop"),
    ("edit_toolbar.rs", 1, "the tool being dragged"),
    ("free_transform.rs", 1, "a toolbar"),
    ("panels/graphic_styles.rs", 1, "the style under the pointer, bigger"),
    ("panels/library_panel.rs", 1, "how tests draw the panel"),
    ("panels/swatches/dnd.rs", 1, "the swatch being dragged"),
    ("titlebar.rs", 1, "the window's buttons over the backdrop of a dialog"),
    ("toolbar.rs", 2, "the floating toolbar and the groups torn off it"),
];

/// The sources of the crate, as (path under `src` with `/`, text without its tests).
fn sources(folder: &Path, under: &str, found: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = format!("{under}{}", path.file_name().unwrap().to_string_lossy());
        if path.is_dir() {
            sources(&path, &format!("{name}/"), found);
        } else if name.ends_with(".rs") && !name.contains("tests") {
            let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
            let code = text.split("#[cfg(test)]\nmod ").next().unwrap_or_default().to_string();
            found.push((name, code));
        }
    }
}

#[test]
fn every_area_is_a_menu_with_a_row_or_says_why_not() {
    let mut found = vec![];
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), "", &mut found);
    assert!(found.len() > 200, "only {} sources read", found.len());
    let mut wrong = vec![];
    for (file, code) in &found {
        let areas =
            code.lines().filter(|l| !l.trim_start().starts_with("//") && (l.contains("egui::Area::new(") || l.contains(" Area::new("))).count();
        let menus = MENUS.iter().filter(|row| row.drawn_in == file).count();
        let others = NOT_MENUS.iter().find(|(f, ..)| f == file).map_or(0, |(_, n, _)| *n);
        if areas != menus + others {
            wrong.push(format!("{file}: {areas} areas, {menus} rows in MENUS and {others} in NOT_MENUS"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
