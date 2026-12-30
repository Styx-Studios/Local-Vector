//! Which presses of a key answer a question: "Save changes?", the OK of a dialog, the Escape that
//! puts one away.
//!
//! Three things make a key answer what nobody has read yet:
//! - egui clicks the focused widget on Enter and Space and leaves the key in the input, so the Enter
//!   on a menu item also reached the OK of the dialog that item opens, drawn later in the same pass.
//! - A key held down repeats, and `key_pressed`, `consume_key` and that click all take a repeat for a
//!   press.
//! - A system file dialog that Enter closes gives the window back with the key still down. egui
//!   forgets the keys that are down when the window loses the keyboard, so their next repeat arrives
//!   as a new press. The same goes for a key held in a floating panel's own window while a question
//!   opens here.
//!
//! So a held key never answers ([`begin_pass`] takes its repeats out, except where Enter and Space
//! write), a question hears the keyboard only from the pass after the one that first showed it
//! ([`asking`]), and what a file dialog left behind is dropped until it goes up.

use egui::{Context, Event, Id, Key};

/// How long after a system dialog a press can still be the key that closed it, when nothing said the
/// key went up. The system waits up to a second before the first repeat of a key.
///
/// A key really pressed in that time is lost and has to be pressed again: nothing tells it from the
/// repeat. That costs a second press; taking the repeat for one would answer, unread, whatever is on
/// the screen now.
const LEFT_DOWN: f64 = 1.2;

/// The keys that answer.
const KEYS: [Key; 3] = [Key::Enter, Key::Space, Key::Escape];

/// Those that close a system dialog as they go down, and are still down when it is gone: a held Escape would
/// go on to cancel the dialog under it. Space clicks a button there as it goes up, so a Space that comes next
/// was really pressed, and most often to write.
const CLOSE_A_DIALOG: &[Key] = &[Key::Enter, Key::Escape];

/// The one that opens a question from another window, and would accept it here. An Escape accepts nothing, and
/// Space clicks nothing: the question took the focus from the buttons.
const OPENS_FROM_AWAY: &[Key] = &[Key::Enter];

/// A key that may still be down from a system dialog or from another window.
#[derive(Clone, Copy)]
struct Left {
    /// The last sign that it is down: the dialog's end, the window having the keyboard back, then
    /// each press.
    down_at: f64,
    /// The keyboard has not come back yet. Coming back from anywhere else says nothing of the key.
    returning: bool,
    /// The pass before this one is the one that was told. An in-line dialog holds that pass, whose
    /// clock can be the one from before it opened.
    just_told: bool,
}

/// By place in [`KEYS`].
#[derive(Clone, Copy, Default)]
struct Held([Option<Left>; KEYS.len()]);

impl Held {
    /// The keyboard went to a window that may give it back with one of `keys` down.
    fn tell(&mut self, keys: &[Key], now: f64) {
        for (left, key) in self.0.iter_mut().zip(KEYS) {
            if keys.contains(&key) {
                *left = Some(Left { down_at: now, returning: true, just_told: true });
            }
        }
    }

    /// A pass starts at `now`: a dialog closed since the last one, or the one before is long gone.
    fn starts(&mut self, closed: bool, now: f64) {
        if closed {
            self.tell(CLOSE_A_DIALOG, now);
            return;
        }
        for left in &mut self.0 {
            let Some(l) = left else { continue };
            // One that is still away can take any time to come back.
            if std::mem::take(&mut l.just_told) {
                l.down_at = now;
            } else if !l.returning && now - l.down_at >= LEFT_DOWN {
                *left = None;
            }
        }
    }

    /// The window has the keyboard back.
    fn back(&mut self, now: f64) {
        for l in self.0.iter_mut().flatten() {
            l.down_at = now;
        }
    }

    /// The key at `place` went down or up. `true`: it is the one left down.
    fn key(&mut self, place: usize, pressed: bool, now: f64) -> bool {
        let Some(left) = self.0.get_mut(place) else { return false };
        match left {
            Some(l) if pressed && now - l.down_at < LEFT_DOWN => {
                l.down_at = now;
                true
            }
            _ => {
                *left = None;
                false
            }
        }
    }
}

fn held_id() -> Id {
    Id::unique("answer-keys-held")
}

fn lines_id() -> Id {
    Id::unique("answer-keys-lines")
}

/// Whether the window loses the keyboard right after a release, `events` being what follows it. The
/// system reports then that every key went up, the ones still down too.
fn loses_the_keyboard(events: &[Event]) -> bool {
    events
        .iter()
        .take_while(|e| !matches!(e, Event::Key { pressed: true, .. } | Event::WindowFocused(true)))
        .any(|e| matches!(e, Event::WindowFocused(false)))
}

/// Takes out of `events` those at the indices `gone`, and the space a press of Space also typed.
fn take_out(events: &mut Vec<Event>, gone: &[usize]) {
    if gone.is_empty() {
        return;
    }
    let space = gone.iter().any(|at| matches!(events.get(*at), Some(Event::Key { key: Key::Space, .. })));
    let mut at = 0;
    events.retain(|e| {
        let stays = !gone.contains(&at) && !(space && matches!(e, Event::Text(text) if text == " "));
        at += 1;
        stays
    });
}

/// Start of a pass, before anything reads the keyboard. Takes out the repeats of a held Enter, Space
/// or Escape, and the key a system dialog left down (`after_dialog`: one closed since the last pass).
/// `type_tool`: the art is being typed in, where a held Enter goes on breaking lines and a held Space
/// goes on writing, as they do in a field that takes them.
pub(crate) fn begin_pass(ctx: &Context, after_dialog: bool, type_tool: bool) {
    let focused = ctx.memory(|m| m.focused());
    let lines = focused.is_some() && ctx.data(|d| d.get_temp::<Id>(lines_id())) == focused;
    let writes = |key: Key| match key {
        Key::Enter => lines || (focused.is_none() && type_tool),
        Key::Space => ctx.text_edit_focused() || (focused.is_none() && type_tool),
        _ => false,
    };
    let writes = KEYS.map(writes);
    let mut held = ctx.data(|d| d.get_temp::<Held>(held_id())).unwrap_or_default();
    ctx.input_mut(|i| {
        let now = i.time;
        held.starts(after_dialog, now);
        // Two dialogs in a row give the keyboard back twice in one pass, so it is over only at the
        // end of it.
        let mut back = false;
        let mut gone = vec![];
        for (at, event) in i.events.iter().enumerate() {
            match event {
                Event::WindowFocused(true) => {
                    held.back(now);
                    back = true;
                }
                Event::Key { key, pressed, repeat, .. } => {
                    let Some(place) = KEYS.iter().position(|k| k == key) else { continue };
                    if !*pressed && i.events.get(at + 1..).is_some_and(loses_the_keyboard) {
                        continue;
                    }
                    let left = held.key(place, *pressed, now);
                    if left || (*pressed && *repeat && !writes.get(place).copied().unwrap_or(false)) {
                        gone.push(at);
                    }
                }
                _ => {}
            }
        }
        if back {
            for l in held.0.iter_mut().flatten() {
                l.returning = false;
            }
        }
        take_out(&mut i.events, &gone);
    });
    ctx.data_mut(|d| d.insert_temp(held_id(), held));
}

/// Says that `field` takes Enter as a new line, in every pass that draws it: there a held Enter goes
/// on, and Enter is no dialog's OK.
pub(crate) fn lines(field: &egui::Response) {
    if field.has_focus() {
        field.ctx.data_mut(|d| d.insert_temp(lines_id(), field.id));
    }
}

/// Whether a question hears the keyboard in this pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    /// Nobody has seen it yet: the keys of this pass are of whatever put it up.
    New,
    /// It is on the screen.
    Ours,
}

/// The question asked last at a place, the pass that drew it and whether it heard the keyboard.
#[derive(Clone, Copy)]
struct Asked {
    pass: u64,
    question: Id,
    turn: Turn,
}

/// The widget with the focus, when it is one that Enter and Space click: a button, a check box, a
/// row. Text and number fields also take drags.
fn focused_button(ctx: &Context) -> Option<Id> {
    let id = ctx.memory(|m| m.focused())?;
    let sense = ctx.read_response(id)?.sense;
    (sense.senses_click() && !sense.senses_drag() && !ctx.text_edit_focused()).then_some(id)
}

/// Called right before a question is drawn, in every pass that draws it: `place` tells the questions
/// drawn by different code apart, and another `question` at the same place is a new one.
///
/// In its first pass Enter, Space and Escape belong to whatever put it up, and nothing drawn from
/// here on gets them; nor does the button that had the focus keep it, or the next press would click
/// what is behind the question, or what was under the same finger in the question before.
pub(crate) fn asking(ctx: &Context, place: Id, question: Id) -> Turn {
    let pass = ctx.cumulative_pass_nr();
    let before = ctx.data(|d| d.get_temp::<Asked>(place)).filter(|b| b.question == question);
    let turn = match before {
        // Drawn twice in this pass: as it was.
        Some(b) if b.pass == pass => b.turn,
        Some(b) if b.pass + 1 == pass => Turn::Ours,
        _ => Turn::New,
    };
    ctx.data_mut(|d| d.insert_temp(place, Asked { pass, question, turn }));
    if turn == Turn::Ours {
        return turn;
    }
    if let Some(id) = focused_button(ctx) {
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
    let away = ctx.input_mut(|i| {
        let presses = |e: &Event| matches!(e, Event::Key { key, pressed: true, .. } if KEYS.contains(key));
        let gone: Vec<usize> = i.events.iter().enumerate().filter(|(_, e)| presses(e)).map(|(at, _)| at).collect();
        take_out(&mut i.events, &gone);
        (!i.focused).then_some(i.time)
    });
    // The window that has the keyboard is another one (a floating panel's): it comes here with the
    // question, and with the key that asked it still down.
    if let Some(now) = away {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Held>(held_id()).tell(OPENS_FROM_AWAY, now));
    }
    Turn::New
}

/// The turn of the question at `place`, as [`asking`] gave it in this pass.
pub(crate) fn turn(ctx: &Context, place: Id) -> Turn {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<Asked>(place)).filter(|a| a.pass == pass).map_or(Turn::New, |a| a.turn)
}

/// Whether `key` went down in this pass. The repeats of a held one don't count.
pub(crate) fn went_down(ctx: &Context, key: Key) -> bool {
    ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key: k, pressed: true, repeat: false, .. } if *k == key)))
}

/// Takes the presses of `key` alone out of the input → whether it went down in this pass. A held
/// one is taken too, and does nothing.
pub(crate) fn take_press(ctx: &Context, key: Key) -> bool {
    let down = went_down(ctx, key);
    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) && down
}

/// Enter as the default answer of the question whose turn it is. With the focus on a button it is
/// the click of that button, and in a field of several lines ([`lines`]) a new line.
pub(crate) fn enter(ctx: &Context, turn: Turn) -> bool {
    if turn != Turn::Ours || !went_down(ctx, Key::Enter) || focused_button(ctx).is_some() {
        return false;
    }
    let focused = ctx.memory(|m| m.focused());
    focused.is_none() || ctx.data(|d| d.get_temp::<Id>(lines_id())) != focused
}

/// Escape as the answer that changes nothing, of the question whose turn it is. It answers only that:
/// the key is taken out of the input.
pub(crate) fn escape(ctx: &Context, turn: Turn) -> bool {
    turn == Turn::Ours && take_press(ctx, Key::Escape)
}

#[cfg(test)]
#[path = "answer_keys_tests.rs"]
mod tests;
