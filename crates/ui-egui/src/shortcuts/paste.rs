use super::{Key, Modifiers, all_shortcuts};

/// The paste command whose V chord `held` holds (Paste in Place for Cmd+Shift+V by default), else
/// Paste: egui reports a paste as an event that doesn't say which keys asked for it.
pub(crate) fn paste_command(held: Modifiers) -> &'static str {
    all_shortcuts()
        .into_iter()
        .find(|(sc, id, _)| sc.logical_key == Key::V && id.starts_with("edit.paste") && held.matches_logically(sc.modifiers))
        .map_or("edit.paste", |(_, id, _)| id)
}

/// Give a copy or cut chord held with more modifiers its key back when it has a shortcut of its own:
/// egui reports every Cmd+C and Cmd+X chord as Copy or Cut, Shift and Alt held too, so Cmd+Shift+C
/// (Align center) copied instead (#1940).
pub(super) fn unclip_chords(i: &mut egui::InputState) {
    if !i.events.iter().any(|e| matches!(e, egui::Event::Copy | egui::Event::Cut)) {
        return;
    }
    let (held, shortcuts) = (i.modifiers, all_shortcuts());
    for e in &mut i.events {
        let (key, own) = match e {
            egui::Event::Copy => (Key::C, "edit.copy"),
            egui::Event::Cut => (Key::X, "edit.cut"),
            _ => continue,
        };
        if shortcuts.iter().any(|(sc, id, _)| sc.logical_key == key && *id != own && held.matches_exact(sc.modifiers)) {
            *e = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: held };
        }
    }
}

/// Whether `key` with `held` is one of the chords egui's window integration reads the clipboard for.
fn pastes(key: Key, held: Modifiers) -> bool {
    key == Key::Paste || (held.command_only() && key == Key::V) || (cfg!(windows) && held.shift && key == Key::Insert)
}

/// Where `events` press a paste chord the host found neither text nor a picture for, and its modifiers.
///
/// The window integration answers a paste chord in one of two ways, never both: with the Paste or
/// PasteImage event of what the clipboard holds, or, when it holds neither (nothing, a PDF, copied
/// files), with the chord's own key. The repeats of a held one are not another paste.
fn textless_press(events: &[egui::Event]) -> Option<(usize, Modifiers)> {
    events.iter().enumerate().find_map(|(at, e)| match e {
        egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } if pastes(*key, *modifiers) => Some((at, *modifiers)),
        _ => None,
    })
}

/// The modifiers of the paste chord that came in `events` as its key ([`textless_press`]).
pub(crate) fn textless_paste(events: &[egui::Event]) -> Option<Modifiers> {
    textless_press(events).map(|(_, held)| held)
}

/// Take the presses of a paste chord out of `events` once it is handled as a paste: the shortcuts would
/// run the chord's command from its key as well, and paste twice. `brought`: a Paste or PasteImage event
/// came too, which any V chord asks for (Cmd+Shift+V, Paste in Place), and a host such as a browser
/// reports beside the key. Without one, the key of such a chord is its own shortcut's.
pub(super) fn take_presses(events: &mut Vec<egui::Event>, brought: bool) {
    events.retain(|e| match e {
        egui::Event::Key { key, pressed: true, modifiers, .. } => !(pastes(*key, *modifiers) || (brought && modifiers.command && *key == Key::V)),
        _ => true,
    });
}

/// Make the paste chord that came in `events` as its key the paste of `text`. The event takes the
/// key's place: with both, the Type tool would paste twice.
pub(crate) fn give_text(events: &mut [egui::Event], text: String) {
    if let Some(press) = textless_press(events).and_then(|(at, _)| events.get_mut(at)) {
        *press = egui::Event::Paste(text);
    }
}
