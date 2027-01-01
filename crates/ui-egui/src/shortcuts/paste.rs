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

/// The modifiers of the paste chord that `event` presses as its key: one the host found neither text nor a
/// picture for.
///
/// The window integration answers each press of a paste chord in one of two ways, never both: with the
/// Paste or PasteImage event of what the clipboard holds, or, when it holds neither (nothing, a PDF, copied
/// files), with the chord's own key. So each such press is a paste of its own, and the repeats of a held one
/// ([`repeats_paste`]) are not.
pub(super) fn textless_press(event: &egui::Event) -> Option<Modifiers> {
    match event {
        egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } if pastes(*key, *modifiers) => Some(*modifiers),
        _ => None,
    }
}

/// Whether `event` is the repeat of a paste chord held, which came as its key.
pub(super) fn repeats_paste(event: &egui::Event) -> bool {
    matches!(event, egui::Event::Key { key, pressed: true, repeat: true, modifiers, .. } if pastes(*key, *modifiers))
}

/// The modifiers of the first paste chord that came in `events` as its key ([`textless_press`]).
pub(crate) fn textless_paste(events: &[egui::Event]) -> Option<Modifiers> {
    events.iter().find_map(textless_press)
}

/// Take the presses of the paste chords out of `events`, where a host such as a browser reports the key
/// beside the Paste or PasteImage event it caused: the shortcuts would run the chord's command from its key
/// as well, and paste twice. Any V chord asks for such an event (Cmd+Shift+V, Paste in Place).
pub(super) fn take_presses(events: &mut Vec<egui::Event>) {
    events.retain(|e| match e {
        egui::Event::Key { key, pressed: true, modifiers, .. } => !(pastes(*key, *modifiers) || (modifiers.command && *key == Key::V)),
        _ => true,
    });
}

/// Make each paste chord that came in `events` as its key a paste of `text`. The event takes the key's
/// place: with both, the Type tool would paste twice.
pub(crate) fn give_text(events: &mut [egui::Event], text: &str) {
    for event in events {
        if textless_press(event).is_some() {
            *event = egui::Event::Paste(text.to_string());
        }
    }
}
