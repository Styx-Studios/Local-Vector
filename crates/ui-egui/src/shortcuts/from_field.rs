//! Closing, and going to another document, while a field has the keyboard. Its keys are its own, so these
//! commands did nothing there: Ctrl+W even deleted the word before the cursor. The field takes what was typed
//! first, in the document it belongs to, and then the command runs.

use craft_keymap::CommandRef;
use egui::{Context, Event, Id};
use serde_json::json;

use super::{run_hit, tab_press, typing_presses};
use crate::LocalvectorApp;

/// The commands that close something: they wait for the field by themselves ([`crate::closing`]).
const CLOSE: &[&str] = &["file.close", "file.closeAll", "app.quit"];

/// The document to go to, once the field gave up the keyboard in a pass that drew it since.
#[derive(Clone, Copy)]
struct Switch {
    command: &'static str,
    let_go: bool,
}

fn switch_id() -> Id {
    Id::unique("switch-from-a-field")
}

/// Takes the presses of those shortcuts out of the input, a held one's repeats too, before the field sees them.
/// `ctx` is that of the window with the field, which can be one a panel floats in.
pub(crate) fn handle(app: &mut LocalvectorApp, ctx: &Context) {
    if let Some(command) = close_press(app, ctx) {
        run_hit(app, ctx, &command);
    } else if let Some(command) = tab_press(ctx) {
        ctx.data_mut(|d| d.insert_temp(switch_id(), Switch { command, let_go: false }));
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

fn close_press(app: &LocalvectorApp, ctx: &Context) -> Option<CommandRef> {
    let (layout, mirror) = (app.dispatcher.layout(), crate::shortcut_editor::current());
    let closes = |e: &Event| {
        let press = craft_keymap::KeyInput::from_egui(e, crate::keymap::platform())?;
        let command = layout.candidates(&press).iter().find_map(|c| crate::keymap::lookup(&mirror.keymap, c))?;
        CLOSE.contains(&command.id.as_str()).then_some(command)
    };
    let mut asked = None;
    ctx.input_mut(|i| {
        let typed_by = typing_presses(&i.events);
        let mut at = 0;
        i.events.retain(|e| {
            let typed = typed_by.contains(&Some(at));
            at += 1;
            let Event::Key { pressed: true, repeat, modifiers, .. } = e else { return true };
            // A character is the field's, one typed with AltGr too.
            if typed || !(modifiers.command || modifiers.ctrl) {
                return true;
            }
            let Some(command) = closes(e) else { return true };
            if !repeat {
                asked = Some(command);
            }
            false
        });
    });
    asked
}

/// Before a pass draws anything: the field gives up the keyboard, and takes its text as it is drawn.
pub(crate) fn begin_pass(ctx: &Context) {
    let Some(switch) = ctx.data(|d| d.get_temp::<Switch>(switch_id())) else { return };
    crate::widgets::take_the_keyboard_from_a_field(ctx);
    ctx.data_mut(|d| d.insert_temp(switch_id(), Switch { let_go: true, ..switch }));
}

/// Before a panel is drawn in a window of its own (`ctx` is that window's): the same for a field there.
pub(crate) fn begin_window(ctx: &Context) {
    if ctx.data(|d| d.get_temp::<Switch>(switch_id())).is_some_and(|s| s.let_go) {
        crate::widgets::take_the_keyboard_from_a_field(ctx);
    }
}

/// After a pass drew everything: goes to the other document, unless the field's text brought up a question.
pub(crate) fn end_pass(app: &mut LocalvectorApp, ctx: &Context) {
    let Some(switch) = ctx.data(|d| d.get_temp::<Switch>(switch_id())).filter(|s| s.let_go) else { return };
    ctx.data_mut(|d| d.remove::<Switch>(switch_id()));
    if app.ui.dialog.is_none() && crate::menus::enabled(app, switch.command) {
        crate::menus::invoke(app, switch.command, json!({}));
    }
    ctx.request_repaint();
}

#[cfg(test)]
#[path = "tests_from_field.rs"]
mod tests;
