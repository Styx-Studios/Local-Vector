//! The whole window without a system, for the tests: each call of a frame as eframe makes them, and
//! the card of an update over it.

use egui::{Event, Key, Modifiers, Pos2};
use localvector_engine::Session;
use localvector_testkit::TestDir;
use serde_json::json;

use crate::{LocalvectorApp, Services, updates_ui};

/// The app's window without a system: each call of the frame, as eframe makes them.
pub(crate) struct Window {
    pub(crate) app: LocalvectorApp,
    pub(crate) ctx: egui::Context,
    /// In the taskbar: only the logic of a frame runs, unless the one before asked for the UI too.
    pub(crate) minimized: bool,
    paints_hidden: bool,
    /// The texts the last frame drew.
    pub(crate) drawn: Vec<String>,
    dir: TestDir,
}

const SCREEN: egui::Vec2 = egui::vec2(1200.0, 800.0);

/// What Windows gives a minimized window that has no frame of the system.
const MINIMIZED: egui::Vec2 = egui::vec2(160.0, 28.0);

/// The releases of the keys `events` press: without them egui takes the next press of the same key for
/// the repeat of a held one.
pub(crate) fn let_go(events: &[Event]) -> Vec<Event> {
    let up = |e: &Event| match e {
        Event::Key { key, physical_key, pressed: true, modifiers, .. } => {
            Some(Event::Key { key: *key, physical_key: *physical_key, pressed: false, repeat: false, modifiers: *modifiers })
        }
        _ => None,
    };
    events.iter().filter_map(up).collect()
}

fn texts(shape: &egui::Shape, drawn: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(text) => drawn.push(text.galley.text().to_string()),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, drawn)),
        _ => {}
    }
}

impl Window {
    /// With a rectangle selected on the canvas.
    pub(crate) fn new() -> Self {
        let mut app = LocalvectorApp::new(Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 50, "height": 20})).unwrap();
        let mut window = Self { app, ctx: egui::Context::default(), minimized: false, paints_hidden: false, drawn: vec![], dir: TestDir::new() };
        for _ in 0..3 {
            window.frame(vec![]);
        }
        window
    }

    pub(crate) fn frame(&mut self, events: Vec<Event>) {
        self.commands(events);
    }

    /// A frame with `events` → what it asks of the window.
    pub(crate) fn commands(&mut self, events: Vec<Event>) -> Vec<egui::ViewportCommand> {
        self.frame_of(egui::RawInput { events, ..Default::default() })
    }

    /// The system asks the window to close (Alt+F4, the taskbar), then two more frames → whether it does.
    pub(crate) fn close(&mut self) -> bool {
        let mut raw = egui::RawInput::default();
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        let stays = self.frame_of(raw).contains(&egui::ViewportCommand::CancelClose);
        self.frame(vec![]);
        self.frame(vec![]);
        !stays
    }

    /// A frame of `raw` → what it asks of the window.
    pub(crate) fn frame_of(&mut self, mut raw: egui::RawInput) -> Vec<egui::ViewportCommand> {
        raw.screen_rect = Some(egui::Rect::from_min_size(Pos2::ZERO, if self.minimized { MINIMIZED } else { SCREEN }));
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().minimized = Some(self.minimized);
        self.app.raw_input_hook(&self.ctx, &mut raw);
        let app = &mut self.app;
        let paints = !self.minimized || self.paints_hidden;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.tick(ui.ctx());
            if paints {
                app.ui(ui);
            }
        });
        out.textures_delta.clear();
        self.drawn.clear();
        out.shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut self.drawn));
        let commands = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default();
        self.paints_hidden = commands.contains(&egui::ViewportCommand::RequestPaintWhileHidden);
        for command in &commands {
            if let egui::ViewportCommand::Minimized(minimized) = command {
                self.minimized = *minimized;
            }
        }
        commands
    }

    /// Puts the card of an update up, unless it is.
    pub(crate) fn offer(&mut self) {
        if !self.card() {
            updates_ui::offer_for_test(&mut self.app, &self.dir);
        }
        for _ in 0..3 {
            self.frame(vec![]);
        }
        assert!(self.card() && crate::widgets::card_open(&self.ctx), "the card is up");
    }

    /// Starts the check at start, which finds an update once the answer is sent to.
    pub(crate) fn check(&mut self) -> std::sync::mpsc::Sender<()> {
        let (found, wait) = std::sync::mpsc::channel();
        updates_ui::find_for_test(&mut self.app, &self.dir, wait);
        self.frame(vec![]);
        found
    }

    /// Whether the updater took this window's lock, which it does on its first frame.
    pub(crate) fn holds_the_update_lock(&self) -> bool {
        craft_update::self_update::window_open(&craft_update::Paths::under(&self.dir)) == Some(true)
    }

    pub(crate) fn card(&self) -> bool {
        self.app.updates_rt.updater.as_ref().is_some_and(|u| u.prompt_open())
    }

    /// Presses a key and lets it go, as the keyboard does: a letter or a digit without Ctrl or Alt
    /// also types its text, which is what the shortcuts of one letter answer to.
    pub(crate) fn press(&mut self, key: Key, modifiers: Modifiers) {
        let event = |pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
        let mut events = vec![Event::ModifiersChanged(modifiers), event(true)];
        if key.name().len() == 1 && !(modifiers.command || modifiers.ctrl || modifiers.alt) {
            events.push(Event::Text(if modifiers.shift { key.name().to_uppercase() } else { key.name().to_lowercase() }));
        }
        self.frame(events);
        self.frame(vec![event(false), Event::ModifiersChanged(Modifiers::NONE)]);
        self.frame(vec![]);
    }

    /// What a key of the app could have changed.
    pub(crate) fn state(&self) -> String {
        let (app, st) = (&self.app, self.app.session.active().unwrap());
        let dialog = app.ui.dialog.as_ref().map(|d| d.kind.clone());
        format!(
            "tool {}, undo {} redo {}, selected {}, dialog {dialog:?}, screen {}, panels {} {}, zoom {} center {:?}, palette {}, documents {}",
            app.session.tool_id(),
            st.history.undo.len(),
            st.history.redo.len(),
            st.selection.objects.len(),
            app.ui.screen_mode,
            app.ui.dock,
            app.ui.toolbar,
            app.views[0].zoom,
            app.views[0].center,
            app.ui.palette_open,
            app.session.documents().len(),
        )
    }
}
